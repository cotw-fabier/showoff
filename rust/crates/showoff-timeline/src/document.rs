//! The video document and its lookups.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use showoff_annot::{Color, Document as AnnotDocument, ObjectId, Point, Rect, Transform, locate};

use crate::model::{
    AudioRole, Camera, CameraKey, Clip, ClipId, CursorSettings, MAX_SPEED, MIN_SPEED, Marker,
    Media, MediaKind, Output, RecordingTracks, StreamKind, Track, TrackId, TrackKind,
};
use crate::show::{Angle, SceneInfo};

/// The version written into every document. Readers refuse a newer one;
/// older ones need no migration (new fields have defaults). 1 was M3's; 2
/// adds storyboards, instances, annotation media, voice tracks; 3 adds
/// shows (angles, scenes, show offsets).
pub const DOCUMENT_VERSION: u32 = 3;

/// The document's `kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    /// The edit of a recording (or an imported video): has a primary.
    #[default]
    Video,
    /// Slides from the library: no primary.
    Storyboard,
    /// A live show's take (M5): no primary; live sources as angles.
    Show,
}

fn black() -> Color {
    Color::rgb(0, 0, 0)
}

/// A video edit: the timeline, annotations, camera, cursor settings and
/// markers. The JSON is the contract's (`docs/notes/WAVE_20261130221546.md`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoDocument {
    /// Format version, [`DOCUMENT_VERSION`].
    pub version: u32,
    /// A recording's edit or a storyboard.
    #[serde(default)]
    pub kind: DocKind,
    /// Media id of the recording (absent in a storyboard); unplaced
    /// annotations, camera keys and markers are in its source time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<String>,
    /// Files the timeline plays from.
    pub media: Vec<Media>,
    /// Behind pictures fitted inside the frame.
    #[serde(default = "black")]
    pub background: Color,
    /// Video tracks first (top to bottom), then audio tracks.
    pub tracks: Vec<Track>,
    /// Annotations, each on a media (absent: the primary), with timing in
    /// that media's source time.
    pub annotations: AnnotDocument,
    /// Crop and zoom.
    pub camera: Camera,
    /// Output size.
    pub output: Output,
    /// Cursor drawing.
    #[serde(default)]
    pub cursor: CursorSettings,
    /// Markers, sorted by time.
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// The next id for a track, clip, link group or annotation. Only grows.
    pub next_id: u64,
    /// Shows: every recorded live source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub angles: Vec<Angle>,
    /// Shows: the plan's scenes as the take saw them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<SceneInfo>,
}

/// Why a document read from JSON was refused.
#[derive(Debug, thiserror::Error)]
pub enum DocumentError {
    /// The text is not a video document.
    #[error("not a video document: {0}")]
    Json(#[from] serde_json::Error),
    /// Written by a newer ShowOff.
    #[error("document version {0} is newer than this build reads ({DOCUMENT_VERSION})")]
    Version(u32),
    /// An invariant does not hold.
    #[error("document is inconsistent: {0}")]
    Invalid(String),
}

/// Largest even number not above `v`, at least 2.
pub(crate) fn even(v: f64) -> u32 {
    let v = v.clamp(2.0, f64::from(u32::MAX - 1)) as u32;
    (v & !1).max(2)
}

impl VideoDocument {
    /// A fresh document for a recording: one video track and one audio
    /// track per audio stream of `media` (with its role), one clip each
    /// covering the whole recording, all linked; no annotations; the camera
    /// on the whole frame; output the frame size (rounded down to even);
    /// the cursor settings given.
    pub fn new_for_recording(
        media: Media,
        tracks: RecordingTracks,
        defaults: CursorSettings,
    ) -> Self {
        let (w, h) = (
            media.width_px.unwrap_or(1).max(1),
            media.height_px.unwrap_or(1).max(1),
        );
        let scale = if tracks.scale.is_finite() && tracks.scale > 0.0 {
            tracks.scale
        } else {
            1.0
        };
        let mut next_id = 1u64;
        let mut alloc = || {
            let id = next_id;
            next_id += 1;
            id
        };
        let duration = media.duration_us.max(0);
        let audio: Vec<_> = media
            .streams
            .iter()
            .filter(|s| s.kind == StreamKind::Audio)
            .cloned()
            .collect();
        let video_track = alloc();
        let audio_tracks: Vec<TrackId> = audio.iter().map(|_| alloc()).collect();
        let video_clip = alloc();
        let link = (duration > 0).then_some(video_clip);
        let clip = |id, stream| Clip {
            link,
            ..Clip::new(id, &media.id, stream, 0, 0, duration)
        };
        let mut all = vec![Track {
            id: video_track,
            kind: TrackKind::Video,
            role: None,
            muted: false,
            gain_db: 0.0,
            clips: if duration > 0 {
                vec![clip(video_clip, None)]
            } else {
                vec![]
            },
        }];
        for (s, track) in audio.iter().zip(audio_tracks) {
            let id = alloc();
            all.push(Track {
                id: track,
                kind: TrackKind::Audio,
                role: s.role,
                muted: false,
                gain_db: 0.0,
                clips: if duration > 0 {
                    vec![clip(id, Some(s.index))]
                } else {
                    vec![]
                },
            });
        }
        let mut annotations = AnnotDocument::new(w, h, scale);
        annotations.next_id = next_id;
        let mut markers: Vec<Marker> = tracks
            .markers_us
            .iter()
            .map(|&t| Marker {
                t_us: t,
                label: None,
            })
            .collect();
        markers.sort_by_key(|m| m.t_us);
        markers.dedup_by_key(|m| m.t_us);
        let frame = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
        VideoDocument {
            version: DOCUMENT_VERSION,
            kind: DocKind::Video,
            primary: Some(media.id.clone()),
            media: vec![media],
            background: black(),
            tracks: all,
            annotations,
            camera: Camera {
                base: frame,
                keys: vec![],
            },
            output: Output {
                width_px: even(f64::from(w)),
                height_px: even(f64::from(h)),
            },
            cursor: defaults,
            markers,
            next_id,
            angles: vec![],
            scenes: vec![],
        }
    }

    /// The document as JSON.
    pub fn to_json(&self) -> String {
        // Plain structs of numbers and strings: serialising cannot fail.
        serde_json::to_string(self).unwrap_or_else(|_| String::from("{}"))
    }

    /// Read a document from JSON and check it.
    pub fn from_json(json: &str) -> Result<Self, DocumentError> {
        let mut doc: VideoDocument = serde_json::from_str(json)?;
        if doc.version > DOCUMENT_VERSION {
            return Err(DocumentError::Version(doc.version));
        }
        doc.check().map_err(DocumentError::Invalid)?;
        // Older documents read as they are and are written as this version.
        doc.version = DOCUMENT_VERSION;
        Ok(doc)
    }

    /// Check the invariants every command keeps.
    pub fn check(&self) -> Result<(), String> {
        let mut ids = HashSet::new();
        let mut take = |id: u64, what: &str| -> Result<(), String> {
            if id >= self.next_id {
                return Err(format!(
                    "{what} id {id} is not below next_id {}",
                    self.next_id
                ));
            }
            if !ids.insert(id) {
                return Err(format!("id {id} is used twice"));
            }
            Ok(())
        };
        let mut media_ids = HashSet::new();
        for m in &self.media {
            if !media_ids.insert(m.id.as_str()) {
                return Err(format!("media id {} is used twice", m.id));
            }
        }
        for m in &self.media {
            if let Some(root) = &m.instance_of {
                match self.media(root) {
                    Some(r) if r.instance_of.is_none() && r.id != m.id => {}
                    _ => {
                        return Err(format!(
                            "media {} is an instance of {root}, which is not a root media",
                            m.id
                        ));
                    }
                }
            }
        }
        match (self.kind, &self.primary) {
            (DocKind::Video, None) => return Err("a video document needs a primary".into()),
            (DocKind::Storyboard, Some(_)) => {
                return Err("a storyboard has no primary".into());
            }
            (DocKind::Show, Some(_)) => return Err("a show has no primary".into()),
            (_, Some(p)) if self.media(p).is_none() => {
                return Err(format!("primary media {p} is not in media"));
            }
            _ => {}
        }
        let mut seen_audio = false;
        for t in &self.tracks {
            take(t.id, "track")?;
            match t.kind {
                TrackKind::Audio => seen_audio = true,
                TrackKind::Video if seen_audio => {
                    return Err(format!("video track {} comes after an audio track", t.id));
                }
                TrackKind::Video if t.role.is_some() => {
                    return Err(format!("video track {} has an audio role", t.id));
                }
                TrackKind::Video => {}
            }
            if !t.gain_db.is_finite() {
                return Err(format!("track {} gain is not finite", t.id));
            }
            let mut prev_end = i64::MIN;
            for c in &t.clips {
                take(c.id, "clip")?;
                let media = self
                    .media(&c.media)
                    .ok_or_else(|| format!("clip {} names unknown media {}", c.id, c.media))?;
                if t.kind == TrackKind::Video && media.kind == MediaKind::Audio {
                    return Err(format!("clip {} puts audio on a video track", c.id));
                }
                if c.hold && (t.kind != TrackKind::Video || media.kind != MediaKind::Video) {
                    return Err(format!(
                        "clip {} holds a frame but is not a video clip on a video track",
                        c.id
                    ));
                }
                if t.kind == TrackKind::Audio {
                    let ok = c
                        .stream
                        .and_then(|s| media.stream(s))
                        .is_some_and(|s| s.kind == StreamKind::Audio);
                    if !ok && media.kind != MediaKind::Audio {
                        return Err(format!("audio clip {} names no audio stream", c.id));
                    }
                }
                if !(c.speed.is_finite() && (MIN_SPEED..=MAX_SPEED).contains(&c.speed)) {
                    return Err(format!("clip {} speed {} is out of range", c.id, c.speed));
                }
                // A hold's source range is free; before a live source's
                // first frame it is negative (shows: show time - offset).
                if (c.source_in_us < 0 && !c.hold)
                    || c.source_out_us <= c.source_in_us
                    || c.len_us() <= 0
                {
                    return Err(format!(
                        "clip {} has an empty or negative source range",
                        c.id
                    ));
                }
                if c.start_us < 0 {
                    return Err(format!("clip {} starts before 0", c.id));
                }
                if c.start_us < prev_end {
                    return Err(format!("clip {} overlaps the clip before it", c.id));
                }
                if !c.gain_db.is_finite() {
                    return Err(format!("clip {} gain is not finite", c.id));
                }
                prev_end = c.end_us();
            }
        }
        for o in &self.annotations.objects {
            take(o.id.0, "annotation")?;
            match &o.media {
                Some(m) if self.media(m).is_none() => {
                    return Err(format!("annotation {} names unknown media {m}", o.id.0));
                }
                None if self.primary.is_none() => {
                    return Err(format!(
                        "annotation {} names no media and there is no primary",
                        o.id.0
                    ));
                }
                _ => {}
            }
        }
        self.annotations.check()?;
        if self.annotations.next_id > self.next_id {
            return Err("annotations.next_id is above next_id".into());
        }
        if !self.camera.base.is_finite() || self.camera.base.is_empty() {
            return Err("camera base is empty".into());
        }
        if !self.camera.keys.windows(2).all(|w| w[0].t_us < w[1].t_us) {
            return Err("camera keys are not sorted by time".into());
        }
        if self
            .camera
            .keys
            .iter()
            .any(|k| !k.rect.is_finite() || k.rect.is_empty())
        {
            return Err("a camera key has an empty rectangle".into());
        }
        if !self.markers.windows(2).all(|w| w[0].t_us < w[1].t_us) {
            return Err("markers are not sorted by time".into());
        }
        if self.output.width_px == 0 || self.output.height_px == 0 {
            return Err("output is empty".into());
        }
        self.check_show()?;
        Ok(())
    }

    /// Whether this is a storyboard.
    pub fn is_storyboard(&self) -> bool {
        self.kind == DocKind::Storyboard
    }

    /// Whether this is a live show's take.
    pub fn is_show(&self) -> bool {
        self.kind == DocKind::Show
    }

    /// Whether the document has a primary recording (kind video). Without
    /// one, the frame is the output and camera keys and markers are
    /// timeline time.
    pub fn has_primary(&self) -> bool {
        self.kind == DocKind::Video
    }

    /// The primary media's id, if there is one.
    pub fn primary_id(&self) -> Option<&str> {
        self.primary.as_deref()
    }

    /// The media with this id.
    pub fn media(&self, id: &str) -> Option<&Media> {
        self.media.iter().find(|m| m.id == id)
    }

    /// The primary recording.
    pub fn primary_media(&self) -> Option<&Media> {
        self.media(self.primary.as_deref()?)
    }

    /// The next free id for a new instance of `root`: `"<root>#<n>"`, the
    /// smallest `n >= 2` not taken.
    pub fn instance_id(&self, root: &str) -> String {
        (2u64..)
            .map(|n| format!("{root}#{n}"))
            .find(|id| self.media(id).is_none())
            .unwrap_or_else(|| format!("{root}#x"))
    }

    /// The frame the camera works in: the primary video's full frame
    /// (source pixels), or the output frame in a storyboard or show.
    pub fn frame_rect(&self) -> Rect {
        if !self.has_primary() {
            Rect::new(
                0.0,
                0.0,
                f64::from(self.output.width_px),
                f64::from(self.output.height_px),
            )
        } else {
            self.annotations.base.rect()
        }
    }

    /// Where the media's whole picture lands in the frame: the frame itself
    /// for the primary; otherwise fitted inside (or, with `fill`, covering)
    /// the frame, centred. `None` for an unknown media; the frame for one
    /// without a size.
    pub fn media_rect(&self, media: &str, fill: bool) -> Option<Rect> {
        let m = self.media(media)?;
        let frame = self.frame_rect();
        if self.primary.as_deref() == Some(media) {
            return Some(frame);
        }
        let (Some(w), Some(h)) = (m.width_px, m.height_px) else {
            return Some(frame);
        };
        if w == 0 || h == 0 {
            return Some(frame);
        }
        let (w, h) = (f64::from(w), f64::from(h));
        let kx = frame.w / w;
        let ky = frame.h / h;
        let k = if fill { kx.max(ky) } else { kx.min(ky) };
        let (rw, rh) = (w * k, h * k);
        let c = frame.center();
        Some(Rect::new(c.x - rw / 2.0, c.y - rh / 2.0, rw, rh))
    }

    /// The track with this id.
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    /// The first track with role voice.
    pub fn voice_track(&self) -> Option<&Track> {
        self.tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio && t.role == Some(AudioRole::Voice))
    }

    /// The slides: the clips of the first video track, in order, without
    /// holds (a hold belongs to the clip slide before it).
    pub fn slides(&self) -> Vec<&Clip> {
        self.tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video)
            .map(|t| t.clips.iter().filter(|c| !c.hold).collect())
            .unwrap_or_default()
    }

    /// The clip with this id, with its track.
    pub fn clip(&self, id: ClipId) -> Option<(&Track, &Clip)> {
        self.tracks
            .iter()
            .find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
    }

    /// The clip and every clip linked to it (sorted by id), or empty for an
    /// unknown id.
    pub fn linked(&self, id: ClipId) -> Vec<ClipId> {
        let Some((_, c)) = self.clip(id) else {
            return vec![];
        };
        let Some(link) = c.link else {
            return vec![id];
        };
        let mut out: Vec<ClipId> = self
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| c.link == Some(link))
            .map(|c| c.id)
            .collect();
        out.sort_unstable();
        out
    }

    /// Length of the timeline: the latest clip end on any track.
    pub fn duration_us(&self) -> i64 {
        self.tracks.iter().map(Track::end_us).max().unwrap_or(0)
    }

    /// The topmost video clip under timeline time `t_us`.
    pub fn clip_at(&self, t_us: i64) -> Option<(&Track, &Clip)> {
        self.tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
            .find_map(|t| t.clip_at(t_us).map(|c| (t, c)))
    }

    /// Every clip under timeline time `t_us`, tracks in order.
    pub fn clips_at(&self, t_us: i64) -> Vec<(&Track, &Clip)> {
        self.tracks
            .iter()
            .filter_map(|t| t.clip_at(t_us).map(|c| (t, c)))
            .collect()
    }

    /// Clips of `media` on the tracks that carry its timing: the video
    /// tracks, or the audio tracks when no video track plays it.
    fn timing_clips<'a>(&'a self, media: &'a str) -> impl Iterator<Item = &'a Clip> + 'a {
        let has_video = self
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Video && t.clips.iter().any(|c| c.media == media));
        let kind = if has_video {
            TrackKind::Video
        } else {
            TrackKind::Audio
        };
        self.tracks
            .iter()
            .filter(move |t| t.kind == kind)
            .flat_map(|t| t.clips.iter())
            .filter(move |c| c.media == media)
    }

    /// Source time of `media` at timeline time `t_us`: through the topmost
    /// clip of it under `t_us` (see [`timeline_to_source`](Self::timeline_to_source)).
    /// `None` where no clip of it plays.
    pub fn timeline_to_source_in(&self, media: &str, t_us: i64) -> Option<i64> {
        self.timing_clips(media)
            .find(|c| c.contains(t_us))
            .map(|c| c.source_at(t_us))
    }

    /// Every timeline time that plays `media`'s source time `source_us`,
    /// sorted.
    pub fn source_to_timeline_in(&self, media: &str, source_us: i64) -> Vec<i64> {
        let mut out: Vec<i64> = self
            .timing_clips(media)
            .filter_map(|c| c.timeline_at(source_us))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The timeline intervals `[start, end)` in which `media`'s source time
    /// in `[in_us, out_us)` plays (absent bounds open), sorted and merged.
    pub fn source_span_to_timeline_in(
        &self,
        media: &str,
        in_us: Option<i64>,
        out_us: Option<i64>,
    ) -> Vec<(i64, i64)> {
        let mut spans: Vec<(i64, i64)> = Vec::new();
        for c in self.timing_clips(media) {
            let lo = in_us.map_or(c.source_in_us, |i| i.max(c.source_in_us));
            let hi = out_us.map_or(c.source_out_us, |o| o.min(c.source_out_us));
            if lo >= hi {
                continue;
            }
            let to_t = |s: i64| {
                (c.start_us + ((s - c.source_in_us) as f64 / c.speed).ceil() as i64)
                    .clamp(c.start_us, c.end_us())
            };
            let (a, b) = (to_t(lo), to_t(hi));
            if a < b {
                spans.push((a, b));
            }
        }
        spans.sort_unstable();
        let mut merged: Vec<(i64, i64)> = Vec::with_capacity(spans.len());
        for (a, b) in spans {
            match merged.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        merged
    }

    /// The primary recording's source time at timeline time `t_us`: through
    /// the topmost clip of the primary media under it. `None` in a gap and
    /// in a storyboard.
    pub fn timeline_to_source(&self, t_us: i64) -> Option<i64> {
        self.timeline_to_source_in(self.primary.as_deref()?, t_us)
    }

    /// Every timeline time that plays primary source time `source_us`,
    /// sorted: none if it was cut away, several if it plays more than once.
    pub fn source_to_timeline(&self, source_us: i64) -> Vec<i64> {
        match self.primary.as_deref() {
            Some(p) => self.source_to_timeline_in(p, source_us),
            None => vec![],
        }
    }

    /// The timeline intervals `[start, end)` in which primary source time in
    /// `[in_us, out_us)` plays (absent bounds open), sorted and merged.
    pub fn source_span_to_timeline(
        &self,
        in_us: Option<i64>,
        out_us: Option<i64>,
    ) -> Vec<(i64, i64)> {
        match self.primary.as_deref() {
            Some(p) => self.source_span_to_timeline_in(p, in_us, out_us),
            None => vec![],
        }
    }

    /// The media an annotation sits on: its own, else the primary.
    pub fn annotation_media(&self, id: ObjectId) -> Option<&str> {
        let o = self.annotations.object(id)?;
        o.media.as_deref().or(self.primary.as_deref())
    }

    /// The timeline intervals in which an annotation shows.
    pub fn annotation_span(&self, id: ObjectId) -> Vec<(i64, i64)> {
        let (Some(o), Some(m)) = (self.annotations.object(id), self.annotation_media(id)) else {
            return vec![];
        };
        self.source_span_to_timeline_in(m, o.in_us, o.out_us)
    }

    /// Source time of an annotation's media at timeline time `t_us`.
    pub fn annotation_source_at(&self, id: ObjectId, t_us: i64) -> Option<i64> {
        self.timeline_to_source_in(self.annotation_media(id)?, t_us)
    }

    /// Annotations shown at timeline time `t_us`, back to front: those whose
    /// media plays at `t_us` and whose span holds its source time there.
    pub fn visible_annotations(&self, t_us: i64) -> Vec<ObjectId> {
        let mut at: HashMap<&str, Option<i64>> = HashMap::new();
        self.annotations
            .objects
            .iter()
            .filter(|o| {
                let Some(m) = o.media.as_deref().or(self.primary.as_deref()) else {
                    return false;
                };
                let s = *at
                    .entry(m)
                    .or_insert_with(|| self.timeline_to_source_in(m, t_us));
                s.is_some_and(|s| o.visible_at(s))
            })
            .map(|o| o.id)
            .collect()
    }

    /// An annotation's animated state at a source time of its media.
    pub fn annotation_transform(&self, id: ObjectId, source_us: i64) -> Option<Transform> {
        self.annotations
            .object(id)
            .map(|o| o.transform_at(source_us))
    }

    /// The time camera keys are in at timeline time `t_us`: the primary's
    /// source time (`None` in a gap), or `t_us` itself in a storyboard or
    /// show.
    pub fn camera_time(&self, t_us: i64) -> Option<i64> {
        if !self.has_primary() {
            Some(t_us)
        } else {
            self.timeline_to_source(t_us)
        }
    }

    /// The view (frame pixels) at camera time `camera_us` (see
    /// [`camera_time`](Self::camera_time)): `base` without keys, else the
    /// keys evaluated with their outgoing eases.
    pub fn camera_at(&self, camera_us: i64) -> Rect {
        let keys = &self.camera.keys;
        match locate(keys, camera_us, |k: &CameraKey| k.t_us, |k| k.ease) {
            None => self.camera.base,
            Some((i, p)) => {
                let a = keys[i].rect;
                match keys.get(i + 1) {
                    Some(b) if p > 0.0 => lerp_rect(a, b.rect, p),
                    _ => a,
                }
            }
        }
    }

    /// The view at timeline time `t_us`; `base` in a gap.
    pub fn camera_at_timeline(&self, t_us: i64) -> Rect {
        match self.camera_time(t_us) {
            Some(s) => self.camera_at(s),
            None => self.camera.base,
        }
    }

    /// The point in frame pixels shown at `p` of the output frame (output
    /// pixels) at camera time `camera_us`.
    pub fn output_to_source(&self, p: Point, camera_us: i64) -> Point {
        let v = self.camera_at(camera_us);
        Point::new(
            v.x + p.x * v.w / f64::from(self.output.width_px.max(1)),
            v.y + p.y * v.h / f64::from(self.output.height_px.max(1)),
        )
    }

    /// A point of the preview (output pixels) at timeline time `t_us`, as
    /// the topmost video clip's media id and a point in that media's pixels
    /// (where annotations on it are drawn). `None` where no video clip
    /// plays. The point may lie outside the picture.
    pub fn output_to_media(&self, p: Point, t_us: i64) -> Option<(String, Point)> {
        let (_, clip) = self.clip_at(t_us)?;
        let v = self.camera_at_timeline(t_us);
        let f = Point::new(
            v.x + p.x * v.w / f64::from(self.output.width_px.max(1)),
            v.y + p.y * v.h / f64::from(self.output.height_px.max(1)),
        );
        if self.primary.as_deref() == Some(clip.media.as_str()) {
            return Some((clip.media.clone(), f));
        }
        let m = self.media(&clip.media)?;
        let r = self.media_rect(&clip.media, clip.fill)?;
        let (w, h) = match (m.width_px, m.height_px) {
            (Some(w), Some(h)) if w > 0 && h > 0 => (f64::from(w), f64::from(h)),
            _ => (r.w, r.h),
        };
        Some((
            clip.media.clone(),
            Point::new((f.x - r.x) * w / r.w, (f.y - r.y) * h / r.h),
        ))
    }
}

fn lerp_rect(a: Rect, b: Rect, p: f64) -> Rect {
    let l = |x: f64, y: f64| x + (y - x) * p;
    Rect::new(l(a.x, b.x), l(a.y, b.y), l(a.w, b.w), l(a.h, b.h))
}
