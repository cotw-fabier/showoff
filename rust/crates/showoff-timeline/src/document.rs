//! The video document and its lookups.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use showoff_annot::{Document as AnnotDocument, ObjectId, Point, Rect, Transform, locate};

use crate::model::{
    Camera, CameraKey, Clip, ClipId, CursorSettings, MAX_SPEED, MIN_SPEED, Marker, Media,
    MediaKind, Output, RecordingTracks, StreamKind, Track, TrackId, TrackKind,
};

/// The version written into every document. Readers refuse a newer one;
/// older ones need no migration (new fields have defaults).
pub const DOCUMENT_VERSION: u32 = 1;

/// The document's `kind`, always `"video"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    /// A video edit.
    #[default]
    Video,
}

/// A video edit: the timeline, annotations, camera, cursor settings and
/// markers. The JSON is the contract's (`docs/notes/WAVE_20261130221546.md`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoDocument {
    /// Format version, [`DOCUMENT_VERSION`].
    pub version: u32,
    /// Always video.
    #[serde(default)]
    pub kind: DocKind,
    /// Media id of the recording; annotation, camera and marker times are
    /// its source time.
    pub primary: String,
    /// Files the timeline plays from.
    pub media: Vec<Media>,
    /// Video tracks first (top to bottom), then audio tracks.
    pub tracks: Vec<Track>,
    /// Annotations over the primary video, with timing.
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
            id,
            media: media.id.clone(),
            stream,
            start_us: 0,
            source_in_us: 0,
            source_out_us: duration,
            speed: 1.0,
            gain_db: 0.0,
            link,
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
            primary: media.id.clone(),
            media: vec![media],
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
        }
    }

    /// The document as JSON.
    pub fn to_json(&self) -> String {
        // Plain structs of numbers and strings: serialising cannot fail.
        serde_json::to_string(self).unwrap_or_else(|_| String::from("{}"))
    }

    /// Read a document from JSON and check it.
    pub fn from_json(json: &str) -> Result<Self, DocumentError> {
        let doc: VideoDocument = serde_json::from_str(json)?;
        if doc.version > DOCUMENT_VERSION {
            return Err(DocumentError::Version(doc.version));
        }
        doc.check().map_err(DocumentError::Invalid)?;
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
        if self.media(&self.primary).is_none() {
            return Err(format!("primary media {} is not in media", self.primary));
        }
        let mut seen_audio = false;
        for t in &self.tracks {
            take(t.id, "track")?;
            match t.kind {
                TrackKind::Audio => seen_audio = true,
                TrackKind::Video if seen_audio => {
                    return Err(format!("video track {} comes after an audio track", t.id));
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
                if c.source_in_us < 0 || c.source_out_us <= c.source_in_us || c.len_us() <= 0 {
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
        Ok(())
    }

    /// The media with this id.
    pub fn media(&self, id: &str) -> Option<&Media> {
        self.media.iter().find(|m| m.id == id)
    }

    /// The primary recording.
    pub fn primary_media(&self) -> Option<&Media> {
        self.media(&self.primary)
    }

    /// The primary video's full frame, source pixels.
    pub fn frame_rect(&self) -> Rect {
        self.annotations.base.rect()
    }

    /// The track with this id.
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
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

    /// Tracks whose clips carry the primary recording's timing: the video
    /// tracks, or the audio tracks when no video track plays it.
    fn primary_tracks(&self) -> impl Iterator<Item = &Track> {
        let has_video = self
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Video && t.clips.iter().any(|c| c.media == self.primary));
        let kind = if has_video {
            TrackKind::Video
        } else {
            TrackKind::Audio
        };
        self.tracks.iter().filter(move |t| t.kind == kind)
    }

    /// The primary recording's source time at timeline time `t_us`: through
    /// the topmost clip of the primary media under it. `None` in a gap.
    pub fn timeline_to_source(&self, t_us: i64) -> Option<i64> {
        self.primary_tracks().find_map(|t| {
            t.clips
                .iter()
                .find(|c| c.media == self.primary && c.contains(t_us))
                .map(|c| c.source_at(t_us))
        })
    }

    /// Every timeline time that plays primary source time `source_us`,
    /// sorted: none if it was cut away, several if it plays more than once.
    pub fn source_to_timeline(&self, source_us: i64) -> Vec<i64> {
        let mut out: Vec<i64> = self
            .primary_tracks()
            .flat_map(|t| t.clips.iter())
            .filter(|c| c.media == self.primary)
            .filter_map(|c| c.timeline_at(source_us))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The timeline intervals `[start, end)` in which primary source time in
    /// `[in_us, out_us)` plays (absent bounds open), sorted and merged.
    pub fn source_span_to_timeline(
        &self,
        in_us: Option<i64>,
        out_us: Option<i64>,
    ) -> Vec<(i64, i64)> {
        let mut spans: Vec<(i64, i64)> = Vec::new();
        for c in self
            .primary_tracks()
            .flat_map(|t| t.clips.iter())
            .filter(|c| c.media == self.primary)
        {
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

    /// Annotations shown at timeline time `t_us`, back to front. None in a
    /// gap.
    pub fn visible_annotations(&self, t_us: i64) -> Vec<ObjectId> {
        let Some(s) = self.timeline_to_source(t_us) else {
            return vec![];
        };
        self.annotations
            .objects
            .iter()
            .filter(|o| o.visible_at(s))
            .map(|o| o.id)
            .collect()
    }

    /// An annotation's animated state at a source time.
    pub fn annotation_transform(&self, id: ObjectId, source_us: i64) -> Option<Transform> {
        self.annotations
            .object(id)
            .map(|o| o.transform_at(source_us))
    }

    /// The view (source pixels) at primary source time `source_us`: `base`
    /// without keys, else the keys evaluated with their outgoing eases.
    pub fn camera_at(&self, source_us: i64) -> Rect {
        let keys = &self.camera.keys;
        match locate(keys, source_us, |k: &CameraKey| k.t_us, |k| k.ease) {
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
        match self.timeline_to_source(t_us) {
            Some(s) => self.camera_at(s),
            None => self.camera.base,
        }
    }

    /// The point in source pixels shown at `p` of the output frame
    /// (output pixels) at primary source time `source_us`.
    pub fn output_to_source(&self, p: Point, source_us: i64) -> Point {
        let v = self.camera_at(source_us);
        Point::new(
            v.x + p.x * v.w / f64::from(self.output.width_px.max(1)),
            v.y + p.y * v.h / f64::from(self.output.height_px.max(1)),
        )
    }
}

fn lerp_rect(a: Rect, b: Rect, p: f64) -> Rect {
    let l = |x: f64, y: f64| x + (y - x) * p;
    Rect::new(l(a.x, b.x), l(a.y, b.y), l(a.w, b.w), l(a.h, b.h))
}
