//! The take builder: a recorded show (its switch log, sources and live
//! annotations) becomes a show document (decision 6 of wave
//! 20261201054417). Also the placement shared with the angle commands.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use showoff_annot::{Document as AnnotDocument, Key, Object, ObjectId, Rect};

use crate::command::TimelineError;
use crate::document::{DOCUMENT_VERSION, DocKind, VideoDocument};
use crate::model::{
    AudioRole, Camera, Clip, ClipId, CursorSettings, MIN_CLIP_US, Marker, Media, MediaKind, Output,
    Track, TrackKind,
};
use crate::show::{Angle, SceneInfo, SceneKind, SceneSource, ShowPlan};

type Result<T> = std::result::Result<T, TimelineError>;

/// One recorded live source of a take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TakeSource {
    /// Its angle id, unique in the take.
    pub angle: String,
    /// The live scenes it served.
    pub scenes: Vec<String>,
    /// Its file, with `show_offset_us` (show time of its first frame).
    pub media: Media,
}

/// A scene switch, at the show time of the key that caused it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switch {
    /// Show time.
    pub at_us: i64,
    /// The scene switched to.
    pub scene: String,
}

/// An annotation drawn live: on a slide or clip scene (`scene`), or (M6)
/// over the screen while a live scene was on the program (`source`, the
/// angle of the recorded source it lands on; `scene` is then empty and left
/// out of the JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowAnnotation {
    /// The slide or clip scene it was drawn on; empty for a live source's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scene: String,
    /// M6: the angle (a [`TakeSource::angle`]) of the live source it was
    /// drawn over. Its geometry is then in that source's media pixels; it
    /// lands on that media in its source time (show time less the media's
    /// `show_offset_us`), clamped to the media's span.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Which visit of that scene, from 0 (not used for a live source's).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub at_visit: u32,
    /// The object; `id` and `media` are replaced, geometry is in the
    /// scene media's pixels, keys (if any) in show time.
    pub object: Object,
    /// Show time the stroke began.
    pub in_us: i64,
    /// Show time it left the screen.
    pub out_us: i64,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// A recorded show, as the core hands it to the builder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowTake {
    /// Length of the show (end of countdown to stop, pauses removed).
    pub duration_us: i64,
    /// The plan as it was when the show started.
    pub plan: ShowPlan,
    /// The recorded live sources.
    #[serde(default)]
    pub sources: Vec<TakeSource>,
    /// The source media carrying the mic and system audio streams.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_from: Option<String>,
    /// The microphone file when no live source carried it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<Media>,
    /// The switch log, in order.
    pub switches: Vec<Switch>,
    /// Times are on the paused clock (must be true).
    pub pauses_removed: bool,
    /// Live annotations.
    #[serde(default)]
    pub annotations: Vec<ShowAnnotation>,
    /// Markers, show time.
    #[serde(default)]
    pub markers: Vec<Marker>,
}

/// Keys of `o` moved from show time to a media's source time.
fn shift_keys(o: &mut Object, offset: i64) {
    for keys in o.keys.values_mut() {
        for k in keys.iter_mut() {
            *k = Key {
                t_us: k.t_us - offset,
                ..*k
            };
        }
    }
}

/// What a program span shows.
#[derive(Debug, Clone)]
pub(crate) enum Placed {
    /// A live source's media.
    Live { media: String },
    /// A slide scene's root media.
    Slide { media: String },
    /// A clip scene's root media and its in / out.
    Clip {
        media: String,
        in_us: i64,
        out_us: i64,
    },
}

/// A program visit while building.
struct Visit {
    scene: String,
    start: i64,
    end: i64,
    nos: Vec<u32>,
    media: String,
}

impl VideoDocument {
    /// A new show document from a take (`show.stop`): what
    /// [`build_show_take`](Self::build_show_take) makes of an empty show.
    pub fn new_show(take: &ShowTake, cursor: CursorSettings) -> Result<VideoDocument> {
        let (w, h) = (take.plan.output.width, take.plan.output.height);
        let empty = VideoDocument {
            version: DOCUMENT_VERSION,
            kind: DocKind::Show,
            primary: None,
            media: vec![],
            background: take.plan.background,
            tracks: vec![],
            annotations: AnnotDocument::new(w.max(1), h.max(1), 1.0),
            camera: Camera {
                base: Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
                keys: vec![],
            },
            output: Output {
                width_px: w,
                height_px: h,
            },
            cursor,
            markers: vec![],
            next_id: 1,
            angles: vec![],
            scenes: vec![],
        };
        empty.build_show_take(take)
    }

    /// The document a take makes of this show: everything rebuilt from the
    /// take (media, tracks, annotations, angles, scenes, markers; camera on
    /// the output frame); cursor settings kept, ids growing. Pure; the
    /// `show_take` command applies it as one step.
    pub fn build_show_take(&self, take: &ShowTake) -> Result<VideoDocument> {
        if !self.is_show() {
            return Err(TimelineError::invalid("a take needs a show document"));
        }
        let plan = &take.plan;
        check_take(take)?;
        let (w, h) = (plan.output.width, plan.output.height);
        let mut doc = VideoDocument {
            version: DOCUMENT_VERSION,
            kind: DocKind::Show,
            primary: None,
            media: vec![],
            background: plan.background,
            tracks: vec![],
            annotations: AnnotDocument::new(w, h, 1.0),
            camera: Camera {
                base: Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
                keys: vec![],
            },
            output: Output {
                width_px: w,
                height_px: h,
            },
            cursor: self.cursor,
            markers: vec![],
            next_id: self.next_id.max(self.annotations.next_id).max(1),
            angles: vec![],
            scenes: vec![],
        };
        // Media: every slide and clip scene's, then the sources.
        for s in &plan.scenes {
            if let Some(m) = s.source.media()
                && doc.media(&m.id).is_none()
            {
                doc.media.push(m.clone());
            }
        }
        for src in &take.sources {
            let mut m = src.media.clone();
            m.angle = Some(src.angle.clone());
            m.instance_of = None;
            doc.media.push(m);
        }
        let source_of = |scene: &str| {
            take.sources
                .iter()
                .find(|s| s.scenes.iter().any(|x| x == scene))
        };
        for s in &take.sources {
            let label = s
                .scenes
                .iter()
                .find_map(|id| plan.scene(id))
                .map(|sc| sc.label.clone())
                .unwrap_or_else(|| s.angle.clone());
            doc.angles.push(Angle {
                id: s.angle.clone(),
                media: s.media.id.clone(),
                label,
                scenes: s.scenes.clone(),
            });
        }
        for s in &plan.scenes {
            let src = source_of(&s.id);
            let range = s.source.clip_range();
            doc.scenes.push(SceneInfo {
                id: s.id.clone(),
                label: s.label.clone(),
                key: s.key,
                kind: s.source.kind(),
                media: s
                    .source
                    .media()
                    .map(|m| m.id.clone())
                    .or_else(|| src.map(|x| x.media.id.clone())),
                angle: src.map(|x| x.angle.clone()),
                fill: s.fill,
                notes: s.notes.clone(),
                in_us: range.map(|r| r.0),
                out_us: range.map(|r| r.1),
            });
        }
        // Tracks: the program, then the audio roles.
        let program = doc.alloc();
        doc.tracks.push(Track {
            id: program,
            kind: TrackKind::Video,
            role: None,
            muted: false,
            gain_db: 0.0,
            clips: vec![],
        });
        let mut audio: Vec<(Media, u32, u64)> = vec![];
        if let Some(id) = &take.audio_from {
            let m = doc.media(id).cloned().ok_or_else(|| {
                TimelineError::invalid(format!("audio_from names no source {id}"))
            })?;
            let roles: Vec<(u32, AudioRole)> = m
                .audio_streams()
                .filter_map(|s| s.role.map(|r| (s.index, r)))
                .collect();
            for (index, role) in roles {
                let t = doc.audio_track_for(Some(role), 0);
                audio.push((m.clone(), index, t));
            }
        } else if let Some(v) = &take.voice {
            doc.register_take(v)?;
            if let Some(s) = v.audio_streams().next().map(|s| s.index) {
                let t = doc.audio_track_for(Some(AudioRole::Mic), 0);
                audio.push((v.clone(), s, t));
            }
        }
        // The program.
        let visits = visits(take);
        let mut placed: Vec<Visit> = Vec::with_capacity(visits.len());
        for v in visits {
            let target = doc.target_for_scene(&v.scene)?;
            let first = doc.place(&target, v.start, v.end - v.start, v.start, &v.scene, None)?;
            let media = doc
                .clip(first)
                .map(|(_, c)| c.media.clone())
                .unwrap_or_default();
            placed.push(Visit { media, ..v });
        }
        // Mic and system audio spanning the show, unlinked.
        for (m, stream, track) in audio {
            let id = doc.alloc();
            let off = m.show_offset();
            let start = off.max(0);
            let source_in = (-off).max(0);
            let source_out = m.duration_us.min(take.duration_us - off);
            if source_out - source_in >= MIN_CLIP_US {
                doc.push_clip(
                    track,
                    Clip::new(id, &m.id, Some(stream), start, source_in, source_out),
                )?;
            }
        }
        // Live annotations on their visit's media, or on their source's.
        for a in &take.annotations {
            if let Some(angle) = &a.source {
                let src = take
                    .sources
                    .iter()
                    .find(|s| &s.angle == angle)
                    .ok_or_else(|| {
                        TimelineError::invalid(format!(
                            "an annotation names unknown source {angle}"
                        ))
                    })?;
                let media = &src.media;
                let offset = media.show_offset();
                let end = media.duration_us;
                let in_t = (a.in_us - offset).clamp(0, (end - 1).max(0));
                let out_t = (a.out_us - offset).clamp(in_t + 1, end.max(in_t + 1));
                if a.out_us - offset <= 0 || a.in_us - offset >= end {
                    // Wholly outside the recording: nothing to keep.
                    continue;
                }
                let mut o = a.object.clone();
                o.id = ObjectId(doc.alloc());
                o.media = Some(media.id.clone());
                o.in_us = Some(a.in_us - offset);
                o.set_in_keeping_time(Some(in_t));
                o.out_us = Some(out_t);
                shift_keys(&mut o, offset);
                doc.annotations.objects.push(o);
                continue;
            }
            let kind = plan.scene(&a.scene).map(|s| s.source.kind());
            match kind {
                None => {
                    return Err(TimelineError::invalid(format!(
                        "an annotation names unknown scene {}",
                        a.scene
                    )));
                }
                Some(k) if k.is_live() => {
                    return Err(TimelineError::invalid(format!(
                        "an annotation is on live scene {}",
                        a.scene
                    )));
                }
                _ => {}
            }
            let mine: Vec<&Visit> = placed.iter().filter(|v| v.scene == a.scene).collect();
            let Some(&first) = mine.first() else {
                return Err(TimelineError::invalid(format!(
                    "an annotation is on scene {}, which was not shown",
                    a.scene
                )));
            };
            let v = mine
                .iter()
                .find(|v| v.nos.contains(&a.at_visit))
                .or_else(|| mine.iter().find(|v| v.start <= a.in_us && a.in_us < v.end))
                .or_else(|| mine.iter().rev().find(|v| v.start <= a.in_us))
                .copied()
                .unwrap_or(first);
            let offset = doc.media(&v.media).map_or(0, Media::show_offset);
            let in_t = a.in_us.clamp(v.start, v.end - 1);
            let out_t = a.out_us.clamp(in_t + 1, v.end);
            let mut o = a.object.clone();
            o.id = ObjectId(doc.alloc());
            o.media = Some(v.media.clone());
            o.in_us = Some(a.in_us - offset);
            o.set_in_keeping_time(Some(in_t - offset));
            o.out_us = Some(out_t - offset);
            shift_keys(&mut o, offset);
            doc.annotations.objects.push(o);
        }
        let mut markers = take.markers.clone();
        markers.sort_by_key(|m| m.t_us);
        markers.dedup_by_key(|m| m.t_us);
        doc.markers = markers;
        doc.annotations.next_id = doc.next_id;
        doc.sort_clips();
        doc.check()
            .map_err(|e| TimelineError::invalid(format!("the take is inconsistent: {e}")))?;
        Ok(doc)
    }

    /// What a scene of this show document shows.
    pub(crate) fn target_for_scene(&self, scene: &str) -> Result<Placed> {
        let info = self
            .scene_info(scene)
            .ok_or_else(|| TimelineError::invalid(format!("no scene {scene}")))?;
        let media = info.media.clone().ok_or_else(|| {
            TimelineError::invalid(format!("scene {scene} has no recorded source"))
        })?;
        Ok(match info.kind {
            SceneKind::Slide => Placed::Slide { media },
            SceneKind::Clip => {
                let dur = self.media(&media).map_or(0, |m| m.duration_us);
                Placed::Clip {
                    media,
                    in_us: info.in_us.unwrap_or(0),
                    out_us: info.out_us.unwrap_or(dur),
                }
            }
            _ => Placed::Live { media },
        })
    }

    /// The media a new visit of a slide or clip root uses: the root itself
    /// when no clip and no annotation uses it, else a new instance.
    fn visit_media(&mut self, root: &str) -> Result<String> {
        let used = self
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .any(|c| c.media == root)
            || self
                .annotations
                .objects
                .iter()
                .any(|o| o.media.as_deref() == Some(root));
        if !used {
            return Ok(root.to_string());
        }
        let m = self
            .media(root)
            .cloned()
            .ok_or_else(|| TimelineError::invalid(format!("no media {root}")))?;
        let id = self.instance_id(root);
        self.media.push(Media {
            id: id.clone(),
            instance_of: Some(root.to_string()),
            show_offset_us: None,
            angle: None,
            ..m
        });
        Ok(id)
    }

    /// Place `target` on the program over `[start, start + len)`, `show`
    /// being the show time at `start`, as the scene `scene`. The first
    /// program clip gets `keep_id` (or a new id); returns its id.
    pub(crate) fn place(
        &mut self,
        target: &Placed,
        start: i64,
        len: i64,
        show: i64,
        scene: &str,
        keep_id: Option<ClipId>,
    ) -> Result<ClipId> {
        let vi = self.first_video_track();
        let program = self.tracks[vi].id;
        let info = self.scene_info(scene).cloned();
        let dress = |c: Clip| Clip {
            fill: info.as_ref().is_some_and(|i| i.fill),
            notes: info.as_ref().and_then(|i| i.notes.clone()),
            scene: Some(scene.to_string()),
            ..c
        };
        let mut first: Option<ClipId> = None;
        let mut next_id = |doc: &mut VideoDocument| -> ClipId {
            match (first, keep_id) {
                (None, Some(k)) => {
                    first = Some(k);
                    k
                }
                (None, None) => {
                    let id = doc.alloc();
                    first = Some(id);
                    id
                }
                _ => doc.alloc(),
            }
        };
        match target {
            Placed::Live { media } => {
                let m = self
                    .media(media)
                    .cloned()
                    .ok_or_else(|| TimelineError::invalid(format!("no media {media}")))?;
                // Before the source's first frame: a hold (of that frame)
                // whose source time is still show time, negative, so the
                // show time of every clip stays exact.
                let pre = (m.show_offset() - show).clamp(0, len);
                if pre > 0 {
                    let id = next_id(self);
                    let src = show - m.show_offset();
                    let c = Clip {
                        hold: true,
                        ..Clip::new(id, media, None, start, src, src + pre)
                    };
                    self.push_clip(program, dress(c))?;
                }
                let (start, len) = (start + pre, len - pre);
                let source_in = (show - m.show_offset()).max(0);
                let play = len.min((m.duration_us - source_in).max(0));
                if play > 0 {
                    let id = next_id(self);
                    let c = Clip::new(id, media, None, start, source_in, source_in + play);
                    self.push_clip(program, dress(c))?;
                }
                if len > play {
                    let id = next_id(self);
                    let c = Clip {
                        hold: true,
                        ..Clip::new(
                            id,
                            media,
                            None,
                            start + play,
                            source_in + play,
                            source_in + len,
                        )
                    };
                    self.push_clip(program, dress(c))?;
                }
            }
            Placed::Slide { media } => {
                let mid = self.visit_media(media)?;
                // Image source time is show time; a show time before 0 (a
                // head trimmed back past it) goes into the media's offset.
                let (offset, s) = if show < 0 {
                    (Some(show), 0)
                } else {
                    (None, show)
                };
                if let Some(m) = self.media.iter_mut().find(|m| m.id == mid) {
                    m.show_offset_us = offset;
                }
                let id = next_id(self);
                let c = Clip::new(id, &mid, None, start, s, s + len);
                self.push_clip(program, dress(c))?;
            }
            Placed::Clip {
                media,
                in_us,
                out_us,
            } => {
                let mid = self.visit_media(media)?;
                if let Some(m) = self.media.iter_mut().find(|m| m.id == mid) {
                    m.show_offset_us = Some(show - in_us);
                }
                let m = self
                    .media(&mid)
                    .cloned()
                    .ok_or_else(|| TimelineError::invalid(format!("no media {mid}")))?;
                let play = len.min((out_us - in_us).max(0));
                if play > 0 {
                    let targets = self.audio_targets(&m);
                    let vid = next_id(self);
                    let link = (!targets.is_empty()).then_some(vid);
                    let c = Clip {
                        link,
                        ..Clip::new(vid, &mid, None, start, *in_us, in_us + play)
                    };
                    self.push_clip(program, dress(c))?;
                    for (stream, track) in targets {
                        let aid = self.alloc();
                        let a = Clip {
                            link,
                            ..Clip::new(aid, &mid, Some(stream), start, *in_us, in_us + play)
                        };
                        self.push_clip(track, a)?;
                    }
                }
                if len > play {
                    let id = next_id(self);
                    let c = Clip {
                        hold: true,
                        ..Clip::new(id, &mid, None, start + play, in_us + play, in_us + len)
                    };
                    self.push_clip(program, dress(c))?;
                }
            }
        }
        first.ok_or_else(|| TimelineError::invalid("nothing to place"))
    }
}

/// Refuse a take that cannot be built.
fn check_take(take: &ShowTake) -> Result<()> {
    let plan = &take.plan;
    if !take.pauses_removed {
        return Err(TimelineError::invalid(
            "a take's times must be on the paused clock (pauses_removed)",
        ));
    }
    if take.duration_us < MIN_CLIP_US {
        return Err(TimelineError::invalid("the show is shorter than 1 ms"));
    }
    plan.check()
        .map_err(|e| TimelineError::invalid(format!("plan: {e}")))?;
    if take.switches.is_empty() {
        return Err(TimelineError::invalid("the take has no switch"));
    }
    let mut prev = i64::MIN;
    for s in &take.switches {
        if s.at_us < prev {
            return Err(TimelineError::invalid("switches must be in order"));
        }
        prev = s.at_us;
        if plan.scene(&s.scene).is_none() {
            return Err(TimelineError::invalid(format!(
                "a switch names unknown scene {}",
                s.scene
            )));
        }
    }
    let scene_media: HashSet<&str> = plan
        .scenes
        .iter()
        .filter_map(|s| s.source.media().map(|m| m.id.as_str()))
        .collect();
    let mut angles = HashSet::new();
    let mut media = HashSet::new();
    let mut served: HashMap<&str, &str> = HashMap::new();
    for src in &take.sources {
        if src.angle.is_empty() || !angles.insert(src.angle.as_str()) {
            return Err(TimelineError::invalid(format!(
                "angle id {:?} is empty or used twice",
                src.angle
            )));
        }
        let m = &src.media;
        if m.kind != MediaKind::Video || m.duration_us <= 0 {
            return Err(TimelineError::invalid(format!(
                "source {} is not a video with a length",
                m.id
            )));
        }
        if m.id.is_empty() || !media.insert(m.id.as_str()) || scene_media.contains(m.id.as_str()) {
            return Err(TimelineError::invalid(format!(
                "source media id {:?} is empty or clashes",
                m.id
            )));
        }
        for sc in &src.scenes {
            match plan.scene(sc) {
                Some(s) if s.source.is_live() => {}
                _ => {
                    return Err(TimelineError::invalid(format!(
                        "source {} serves {sc}, which is not a live scene",
                        m.id
                    )));
                }
            }
            if served.insert(sc.as_str(), m.id.as_str()).is_some() {
                return Err(TimelineError::invalid(format!(
                    "scene {sc} has two sources"
                )));
            }
        }
    }
    if let Some(v) = &take.voice
        && (media.contains(v.id.as_str()) || scene_media.contains(v.id.as_str()))
    {
        return Err(TimelineError::invalid(format!(
            "voice media id {} clashes",
            v.id
        )));
    }
    if let Some(a) = &take.audio_from
        && !media.contains(a.as_str())
    {
        return Err(TimelineError::invalid(format!(
            "audio_from names no source {a}"
        )));
    }
    for s in &take.switches {
        if let Some(sc) = plan.scene(&s.scene)
            && matches!(
                sc.source,
                SceneSource::Display { .. }
                    | SceneSource::Window { .. }
                    | SceneSource::Region { .. }
            )
            && !served.contains_key(s.scene.as_str())
            && s.at_us < take.duration_us
        {
            return Err(TimelineError::invalid(format!(
                "scene {} was switched to but has no recorded source",
                s.scene
            )));
        }
    }
    Ok(())
}

/// The program's visits: one per switch that changed the scene, covering
/// `[0, duration)` end to end, visits under 1 ms dropped (the one before
/// runs on), neighbours of one scene merged.
fn visits(take: &ShowTake) -> Vec<Visit> {
    let mut counts: HashMap<&str, u32> = HashMap::new();
    let mut raw: Vec<Visit> = vec![];
    for s in &take.switches {
        if raw.last().is_some_and(|v| v.scene == s.scene) {
            continue;
        }
        let n = counts.entry(s.scene.as_str()).or_insert(0);
        let no = *n;
        *n += 1;
        let at = s.at_us.clamp(0, take.duration_us);
        if let Some(last) = raw.last_mut() {
            last.end = at;
        }
        raw.push(Visit {
            scene: s.scene.clone(),
            start: at,
            end: take.duration_us,
            nos: vec![no],
            media: String::new(),
        });
    }
    if let Some(f) = raw.first_mut() {
        f.start = 0;
    }
    let mut kept: Vec<Visit> = vec![];
    let mut carry: Option<i64> = None;
    for mut v in raw {
        if v.end - v.start < MIN_CLIP_US {
            match kept.last_mut() {
                Some(last) => last.end = v.end,
                None => carry = Some(carry.unwrap_or(v.start)),
            }
            continue;
        }
        if let Some(c) = carry.take() {
            v.start = c;
        }
        match kept.last_mut() {
            Some(last) if last.scene == v.scene => {
                last.end = v.end;
                last.nos.extend(v.nos);
            }
            _ => kept.push(v),
        }
    }
    kept
}
