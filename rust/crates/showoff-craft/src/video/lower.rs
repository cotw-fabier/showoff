//! A video document and its fx layers as a [`Scene`].

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use showoff_annot::lower::{Drawing, Hole, Layer, Plate, TextLayer, TextPlacement};
use showoff_annot::{Color, Key, ObjectId, Point, Rect};
use showoff_timeline::{Ease, MediaKind, StreamKind, TrackKind, VideoDocument};

use super::fx::FxLayers;
use super::scene::{
    AudioTrack, EKey, Lane, Look, MediaClip, Motion, ParamKeys, ParamSet, Scene, Unit, Val,
    hash_bytes, sample_keys,
};
use super::time::Segment;
use crate::project::{spotlight_grey, whole_pixels};

/// What the engine reported about a media file on import.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Facts {
    /// Picture size, pixels.
    pub size: Option<(u32, u32)>,
    /// Frame rate as a fraction.
    pub fps: Option<(i64, i64)>,
}

/// How long a click ring grows and fades, microseconds.
const RING_US: i64 = 450_000;
/// Click ring lanes (rings closer together than [`RING_US`] use the next).
const RING_LANES: usize = 3;
/// Diameter of the click ring picture, pixels (drawn at 100 % when fully
/// grown; it starts at [`RING_START_SCALE`]).
const RING_PX: u32 = 72;
const RING_START_SCALE: f64 = 30.0;
/// Largest sequence side; a camera range larger than this is drawn smaller.
const MAX_FRAME_SIDE: f64 = 8192.0;

/// Where a media's pixels go in the frame: `frame = offset + scale * px`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Place {
    /// Frame pixels per media pixel.
    pub scale: f64,
    /// Frame position of the media's top left corner.
    pub offset: (f64, f64),
}

impl Place {
    fn rect(&self, r: Rect) -> Rect {
        Rect::new(
            self.offset.0 + self.scale * r.x,
            self.offset.1 + self.scale * r.y,
            r.w * self.scale,
            r.h * self.scale,
        )
    }

    /// Whether media pixels are frame pixels (only moved).
    fn unscaled(&self) -> bool {
        (self.scale - 1.0).abs() < 1e-9
    }
}

/// A picture of `size` fitted inside `frame` (or, with `fill`, covering
/// it), centred.
pub(crate) fn fit(size: (u32, u32), frame: (u32, u32), fill: bool) -> Place {
    let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    let (fw, fh) = (f64::from(frame.0), f64::from(frame.1));
    let s = if fill {
        (fw / w).max(fh / h)
    } else {
        (fw / w).min(fh / h)
    };
    // A slide of the frame's own size is placed exactly, unscaled.
    let s = if (s - 1.0).abs() < 1e-6 { 1.0 } else { s };
    Place {
        scale: s,
        offset: ((fw - w * s) / 2.0, (fh - h * s) / 2.0),
    }
}

/// How long a clip of `media` plays before it reaches the end of its file
/// and holds the last frame, and the time of that frame. `None`: it never
/// holds (an image, or a clip that ends inside its file).
fn hold_split(
    c: &showoff_timeline::Clip,
    media: Option<&showoff_timeline::Media>,
    fps: Option<(i64, i64)>,
) -> Option<(i64, i64)> {
    let m = media?;
    if m.kind != MediaKind::Video
        || m.duration_us <= 0
        || (c.source_out_us <= m.duration_us && !compat::hold(c))
    {
        return None;
    }
    let (n, d) = fps.unwrap_or((60, 1));
    let frame_us = (1_000_000 * d.max(1) + n.max(1) - 1) / n.max(1);
    let last = (m.duration_us - frame_us).max(0);
    let played = if c.source_in_us >= m.duration_us {
        0
    } else {
        showoff_timeline::timeline_len(m.duration_us - c.source_in_us, c.speed).min(c.len_us())
    };
    Some((played, last))
}

/// The scene of `doc`, with media paths resolved against `bundle`.
///
/// `facts` holds what the engine knows of each media id (size, rate); the
/// document's own sizes are used when the engine has none. `fx` is the
/// primary recording's; `media_fx` holds the fx of other media (the live
/// angles of a show), each in that media's pixels and source time.
pub(crate) fn scene_for(
    doc: &VideoDocument,
    bundle: &Path,
    fx: &FxLayers,
    media_fx: &[(String, FxLayers)],
    facts: &dyn Fn(&str) -> Option<Facts>,
) -> Scene {
    let primary: Option<String> = compat::primary(doc).map(str::to_owned);
    let storyboard = compat::is_storyboard(doc) || primary.is_none();
    let media_size = |id: &str| -> (u32, u32) {
        facts(id)
            .and_then(|f| f.size)
            .or_else(|| {
                doc.media(id)
                    .and_then(|m| Some((m.width_px?, m.height_px?)))
            })
            .unwrap_or((1920, 1080))
    };

    // The frame, and where the primary recording sits in it.
    let (frame, fps, primary_place) = match (&primary, storyboard) {
        (Some(primary), false) => {
            let source = media_size(primary);
            let fps = facts(primary).and_then(|f| f.fps).unwrap_or((60, 1));
            // The frame covers every view the camera takes, at source pixel
            // scale, with the output's aspect.
            let aspect = doc.output.aspect().max(1e-3);
            let mut range = doc.camera.base;
            for k in &doc.camera.keys {
                range = range.union(k.rect);
            }
            if range.is_empty() {
                range = Rect::new(0.0, 0.0, f64::from(source.0), f64::from(source.1));
            }
            let mut fw = range.w.max(range.h * aspect);
            let mut fh = fw / aspect;
            let fit = (MAX_FRAME_SIDE / fw).min(MAX_FRAME_SIDE / fh).min(1.0);
            fw *= fit;
            fh *= fit;
            let frame = (even(fw), even(fh));
            // At fit < 1 the content would have to be scaled too; frames that
            // large are not made by the recorder, so the range is centred
            // unscaled and the camera crops it.
            let offset = (
                (f64::from(frame.0) - range.w) / 2.0 - range.x,
                (f64::from(frame.1) - range.h) / 2.0 - range.y,
            );
            (frame, fps, Some(Place { scale: 1.0, offset }))
        }
        _ => {
            // A storyboard: the output frame, at the fastest video slide's
            // rate (30 when there is none), at most 60.
            let frame = (
                even(f64::from(doc.output.width_px.clamp(2, 8192))),
                even(f64::from(doc.output.height_px.clamp(2, 8192))),
            );
            let fps = doc
                .media
                .iter()
                .filter(|m| m.kind == MediaKind::Video)
                .filter_map(|m| facts(&m.id).and_then(|f| f.fps))
                .filter(|f| f.0 > 0 && f.1 > 0 && f.0 <= 60 * f.1)
                .max_by(|a, b| (a.0 * b.1).cmp(&(b.0 * a.1)))
                .unwrap_or((30, 1));
            (frame, fps, None)
        }
    };
    // The frame's origin in document frame coordinates (`frame_rect`).
    let origin = primary_place.map_or((0.0, 0.0), |p| p.offset);
    let place_of = |c: &showoff_timeline::Clip| -> Place {
        if let Some(p) = primary_place
            && Some(&c.media) == primary.as_ref()
        {
            return p;
        }
        // Where the document says the picture lands (the editor maps points
        // with the same rectangle), else fitted by the engine's size.
        let known = doc
            .media(&c.media)
            .and_then(|m| Some((m.width_px?, m.height_px?)))
            .filter(|s| s.0 > 0 && s.1 > 0);
        match (known, doc.media_rect(&c.media, compat::fill(c))) {
            (Some((w, _)), Some(r)) => {
                let k = r.w / f64::from(w);
                Place {
                    scale: if (k - 1.0).abs() < 1e-6 { 1.0 } else { k },
                    offset: (r.x + origin.0, r.y + origin.1),
                }
            }
            _ => fit(media_size(&c.media), frame, compat::fill(c)),
        }
    };

    let media = doc
        .media
        .iter()
        .map(|m| {
            let p = Path::new(&m.path);
            let path = if p.is_absolute() {
                p.to_path_buf()
            } else {
                bundle.join(p)
            };
            (m.id.clone(), path)
        })
        .collect();

    // Media tracks.
    let audio_index = |media: &str, stream: Option<u32>| -> Option<usize> {
        let m = doc.media(media)?;
        let s = stream?;
        Some(
            m.streams
                .iter()
                .filter(|x| x.kind == StreamKind::Audio && x.index < s)
                .count(),
        )
    };
    let fps_of = |id: &str| facts(id).and_then(|f| f.fps);
    let video_clips = |c: &showoff_timeline::Clip| -> Vec<MediaClip> {
        let place = place_of(c);
        let size = media_size(&c.media);
        let whole = MediaClip {
            media: c.media.clone(),
            audio_stream: None,
            start_us: c.start_us,
            len_us: c.len_us(),
            source_in_us: c.source_in_us,
            speed: c.speed,
            gain_db: f64::from(c.gain_db),
            centre: (
                place.offset.0 + f64::from(size.0) * place.scale / 2.0,
                place.offset.1 + f64::from(size.1) * place.scale / 2.0,
            ),
            scale: place.scale,
            hold_us: None,
        };
        let Some((played, last)) = hold_split(c, doc.media(&c.media), fps_of(&c.media)) else {
            return vec![whole];
        };
        if compat::hold(c) {
            // A hold clip: the frame at its source in point (a clip scene
            // whose out point is before the file's end), at most the last
            // frame, for its whole length.
            return vec![MediaClip {
                hold_us: Some(c.source_in_us.clamp(0, last)),
                ..whole
            }];
        }
        let mut out = Vec::with_capacity(2);
        if played > 0 {
            out.push(MediaClip {
                len_us: played,
                ..whole.clone()
            });
        }
        if whole.len_us > played {
            out.push(MediaClip {
                start_us: whole.start_us + played,
                len_us: whole.len_us - played,
                source_in_us: c.source_in_us.max(last),
                hold_us: Some(last),
                ..whole
            });
        }
        out
    };
    let audio_clip = |c: &showoff_timeline::Clip| -> Option<MediaClip> {
        let mut len = c.len_us();
        if let Some(m) = doc.media(&c.media)
            && m.duration_us > 0
            && c.source_out_us > m.duration_us
        {
            // Past the end of the file there is no sound (a held picture).
            len = if c.source_in_us >= m.duration_us {
                0
            } else {
                showoff_timeline::timeline_len(m.duration_us - c.source_in_us, c.speed).min(len)
            };
        }
        (len > 0).then(|| MediaClip {
            media: c.media.clone(),
            audio_stream: audio_index(&c.media, c.stream),
            start_us: c.start_us,
            len_us: len,
            source_in_us: c.source_in_us,
            speed: c.speed,
            gain_db: f64::from(c.gain_db),
            centre: (0.0, 0.0),
            scale: 1.0,
            hold_us: None,
        })
    };
    let video: Vec<Vec<MediaClip>> = doc
        .tracks
        .iter()
        .rev()
        .filter(|t| t.kind == TrackKind::Video)
        .map(|t| t.clips.iter().flat_map(video_clips).collect())
        .collect();
    let audio: Vec<AudioTrack> = doc
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .map(|t| AudioTrack {
            muted: t.muted,
            gain_db: f64::from(t.gain_db),
            clips: t.clips.iter().filter_map(audio_clip).collect(),
        })
        .collect();
    let duration = video
        .iter()
        .flatten()
        .chain(audio.iter().flat_map(|a| &a.clips))
        .map(|c| c.start_us + c.len_us)
        .max()
        .unwrap_or(0);

    // Runs of one media placed one way (topmost track wins an overlap).
    let segments_of = |media: &str, place: Place| -> Vec<Segment> {
        let mut segments: Vec<Segment> = Vec::new();
        for t in doc.tracks.iter().filter(|t| t.kind == TrackKind::Video) {
            for c in t
                .clips
                .iter()
                .filter(|c| c.media == media && place_of(c) == place)
            {
                let s = Segment {
                    start_us: c.start_us,
                    len_us: c.len_us(),
                    source_in_us: c.source_in_us,
                    speed: c.speed,
                };
                let overlaps = segments.iter().any(|o| {
                    s.start_us < o.start_us + o.len_us && o.start_us < s.start_us + s.len_us
                });
                if !overlaps && s.len_us > 0 {
                    segments.push(s);
                }
            }
        }
        segments.sort_by_key(|s| s.start_us);
        segments
    };
    // Every way a media is placed (one, unless its clips differ in `fill`).
    let places_of = |media: &str| -> Vec<Place> {
        let mut out: Vec<Place> = Vec::new();
        for t in doc.tracks.iter().filter(|t| t.kind == TrackKind::Video) {
            for c in t.clips.iter().filter(|c| c.media == media) {
                let p = place_of(c);
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        out
    };

    let mut under: Vec<Lane> = Vec::new();
    let primary_segments = match (&primary, primary_place) {
        (Some(id), Some(place)) => segments_of(id, place),
        _ => Vec::new(),
    };
    if let Some(place) = primary_place {
        let lane = |units: Vec<Unit>| Lane {
            units,
            segments: primary_segments.clone(),
        };
        if let Some(cursor) = &fx.cursor {
            under.extend(
                cursor_units(cursor, place)
                    .into_iter()
                    .map(|u| lane(vec![u])),
            );
        }
        under.extend(ring_lanes(&fx.clicks, place).into_iter().map(lane));
    }
    // The cursor and clicks of every other media with an input track (a
    // show's live angles), over that media's runs, placed as it is.
    let mut media_over: Vec<Lane> = Vec::new();
    for (media_id, mfx) in media_fx {
        if Some(media_id) == primary.as_ref() {
            continue;
        }
        let mut all_segments: Vec<Segment> = Vec::new();
        for place in places_of(media_id) {
            let segments = segments_of(media_id, place);
            if segments.is_empty() {
                continue;
            }
            let lane = |units: Vec<Unit>| Lane {
                units,
                segments: segments.clone(),
            };
            if let Some(cursor) = &mfx.cursor {
                under.extend(
                    cursor_units(cursor, place)
                        .into_iter()
                        .map(|u| lane(vec![u])),
                );
            }
            under.extend(ring_lanes(&mfx.clicks, place).into_iter().map(lane));
            for s in segments {
                let overlaps = all_segments.iter().any(|o| {
                    s.start_us < o.start_us + o.len_us && o.start_us < s.start_us + s.len_us
                });
                if !overlaps {
                    all_segments.push(s);
                }
            }
        }
        all_segments.sort_by_key(|s| s.start_us);
        if all_segments.is_empty() {
            continue;
        }
        media_over.extend(
            keystroke_lanes(&mfx.keystrokes, frame)
                .into_iter()
                .map(|units| Lane {
                    units,
                    segments: all_segments.clone(),
                }),
        );
    }

    // Annotations, media by media: blur and pixelate, then spotlights, then
    // drawings (the still editor's order), each object with its own span.
    let mut by_media: Vec<(String, Vec<showoff_annot::Object>)> = Vec::new();
    for o in &doc.annotations.objects {
        let Some(m) = compat::object_media(o).or(primary.as_deref()) else {
            continue;
        };
        match by_media.iter_mut().find(|(id, _)| id == m) {
            Some((_, objects)) => objects.push(o.clone()),
            None => by_media.push((m.to_owned(), vec![o.clone()])),
        }
    }
    for (media_id, objects) in by_media {
        let places = places_of(&media_id);
        if places.is_empty() {
            continue;
        }
        let size = media_size(&media_id);
        let base = if Some(&media_id) == primary.as_ref() {
            doc.annotations.base
        } else {
            showoff_annot::BaseImage {
                width_px: size.0,
                height_px: size.1,
                scale: 1.0,
            }
        };
        let sub = showoff_annot::Document {
            version: doc.annotations.version,
            base,
            crop: None,
            objects,
            next_id: doc.annotations.next_id,
        };
        let lowered = showoff_annot::lower_with(&sub, &crate::text::EngineText);
        let objects: BTreeMap<ObjectId, &showoff_annot::Object> =
            sub.objects.iter().map(|o| (o.id, o)).collect();
        let pivots: BTreeMap<ObjectId, Point> = crate::measured_bounds(&sub)
            .into_iter()
            .map(|(id, r)| (id, r.center()))
            .collect();
        for place in places {
            let segments = segments_of(&media_id, place);
            annotation_lanes(
                &mut under, &lowered, &objects, &pivots, &media_id, size, place, &segments,
            );
        }
    }

    // The camera: a Transform that brings the view to the whole frame.
    let full = Rect::new(0.0, 0.0, f64::from(frame.0), f64::from(frame.1));
    let camera = match primary_place {
        Some(place) => {
            let base_view = doc.camera.base.translate(place.offset.0, place.offset.1);
            if doc.camera.keys.is_empty() && near(base_view, full) {
                None
            } else {
                Some((
                    camera_keys(doc, frame, place.offset),
                    primary_segments.clone(),
                ))
            }
        }
        None => {
            // A storyboard's camera: output pixels, keys in timeline time,
            // over the whole timeline.
            let base = doc.camera.base;
            if (doc.camera.keys.is_empty() && (base.is_empty() || near(base, full)))
                || duration <= 0
            {
                None
            } else {
                Some((
                    camera_keys(doc, frame, (0.0, 0.0)),
                    vec![Segment {
                        start_us: 0,
                        len_us: duration,
                        source_in_us: 0,
                        speed: 1.0,
                    }],
                ))
            }
        }
    };

    let mut over: Vec<Lane> = if primary_place.is_some() {
        keystroke_lanes(&fx.keystrokes, frame)
            .into_iter()
            .map(|units| Lane {
                units,
                segments: primary_segments.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };
    over.extend(media_over);

    Scene {
        frame,
        fps,
        // An empty storyboard (a presenter showing no slide) still shows
        // its background.
        background: storyboard.then(|| (compat::background(doc), duration.max(1_000_000))),
        media,
        video,
        audio,
        under,
        camera,
        over,
    }
}

/// The lanes of one media's lowered annotations, placed by `place` and laid
/// over `segments`.
#[allow(clippy::too_many_arguments)]
fn annotation_lanes(
    under: &mut Vec<Lane>,
    lowered: &showoff_annot::lower::Scene,
    objects: &BTreeMap<ObjectId, &showoff_annot::Object>,
    pivots: &BTreeMap<ObjectId, Point>,
    media: &str,
    size: (u32, u32),
    place: Place,
    segments: &[Segment],
) {
    let lane = |unit: Unit| Lane {
        units: vec![unit],
        segments: segments.to_vec(),
    };
    let span_of = |id: ObjectId| {
        objects
            .get(&id)
            .map_or((None, None), |o| (o.in_us, o.out_us))
    };
    let picture = vec![
        ParamSet {
            effect: "motion",
            param: "position",
            value: Val::V(
                place.offset.0 + f64::from(size.0) * place.scale / 2.0,
                place.offset.1 + f64::from(size.1) * place.scale / 2.0,
            ),
        },
        ParamSet {
            effect: "motion",
            param: "scale",
            value: Val::F(100.0 * place.scale),
        },
    ];
    for r in &lowered.regions {
        let Some(rect) = whole_pixels(r.rect) else {
            continue;
        };
        let look = match r.effect {
            showoff_annot::lower::RegionEffect::Blur { radius, feather } => Look::Blur {
                media: media.to_owned(),
                rect,
                radius,
                feather,
                size,
            },
            showoff_annot::lower::RegionEffect::Pixelate { cell_size } => Look::Pixelate {
                media: media.to_owned(),
                cell: cell_size,
                rect,
                size,
            },
        };
        under.push(lane(Unit {
            look,
            span: span_of(r.object),
            statics: picture.clone(),
            keys: Vec::new(),
        }));
    }
    if let Some(s) = &lowered.spotlight {
        let grey = spotlight_grey(s.dim);
        if grey < 255 {
            let mut ids: Vec<ObjectId> = s.holes.iter().map(|h| h.object).collect();
            ids.dedup();
            for id in ids {
                let holes: Vec<Hole> = s
                    .holes
                    .iter()
                    .filter(|h| h.object == id)
                    .map(|h| Hole {
                        rect: place.rect(h.rect),
                        corner_radius: h.corner_radius * place.scale,
                        ..h.clone()
                    })
                    .collect();
                under.push(lane(Unit {
                    look: Look::Dim { grey },
                    span: span_of(id),
                    statics: Vec::new(),
                    keys: Vec::new(),
                }));
                under.push(lane(Unit {
                    look: Look::Holes { grey, holes },
                    span: span_of(id),
                    statics: Vec::new(),
                    keys: Vec::new(),
                }));
            }
        }
    }
    for d in &lowered.drawings {
        let object = objects.get(&d.object);
        // A laser's picture changes with time: one unit per stretch of
        // frames, all on one lane (their spans do not overlap).
        let slices = object.map_or_else(Vec::new, |o| showoff_annot::laser_slices(o, 1e6 / 60.0));
        if !slices.is_empty() {
            let units = slices
                .into_iter()
                .map(|s| {
                    let piece = Drawing {
                        layers: s.layers,
                        ..d.clone()
                    };
                    drawing_unit(&piece, object, pivots, place, (Some(s.start_us), s.end_us))
                })
                .collect();
            under.push(Lane {
                units,
                segments: segments.to_vec(),
            });
            continue;
        }
        under.push(lane(drawing_unit(
            d,
            object,
            pivots,
            place,
            span_of(d.object),
        )));
    }
}

/// The unit of one drawing (or one stretch of a laser's), placed by `place`
/// and moved by its object's keys, showing over `span`.
fn drawing_unit(
    d: &Drawing,
    object: Option<&&showoff_annot::Object>,
    pivots: &BTreeMap<ObjectId, Point>,
    place: Place,
    span: (Option<i64>, Option<i64>),
) -> Unit {
    {
        let pivot = pivots.get(&d.object).copied().unwrap_or_default();
        let keys = object.map(|o| &o.keys).filter(|k| !k.is_empty());
        let mut unit = Unit {
            look: Look::Drawing(Drawing {
                layers: if place.unscaled() {
                    d.layers
                        .iter()
                        .map(|l| translate(l, place.offset))
                        .collect()
                } else {
                    d.layers.clone()
                },
                ..d.clone()
            }),
            span,
            statics: Vec::new(),
            keys: Vec::new(),
        };
        if place.unscaled() {
            // Layers are in frame pixels: Motion pivots on the frame point.
            if let Some(keys) = keys {
                let p = Point::new(pivot.x + place.offset.0, pivot.y + place.offset.1);
                animate(&mut unit, keys, p, p, 1.0, d.opacity);
            }
        } else {
            // Layers are in media pixels: Motion scales them into the frame.
            let at = Point::new(
                place.offset.0 + place.scale * pivot.x,
                place.offset.1 + place.scale * pivot.y,
            );
            let none = BTreeMap::new();
            animate(
                &mut unit,
                keys.unwrap_or(&none),
                pivot,
                at,
                place.scale,
                d.opacity,
            );
        }
        unit
    }
}

/// What this crate reads of the document that the M4 contract added, in
/// one place.
mod compat {
    use showoff_timeline::{Clip, VideoDocument};

    /// The primary recording's media id, if the document has one.
    pub(super) fn primary(doc: &VideoDocument) -> Option<&str> {
        doc.primary_id()
    }

    /// Whether the document is a storyboard.
    pub(super) fn is_storyboard(doc: &VideoDocument) -> bool {
        doc.is_storyboard()
    }

    /// The colour behind fitted slides (opaque: alpha is ignored, the
    /// frame is always opaque).
    pub(super) fn background(doc: &VideoDocument) -> [u8; 3] {
        let c = doc.background;
        [c.r, c.g, c.b]
    }

    /// Whether a clip covers the frame (cropped) instead of fitting in it.
    pub(super) fn fill(clip: &Clip) -> bool {
        clip.fill
    }

    /// Whether a clip shows its media's last frame for its whole length.
    pub(super) fn hold(clip: &Clip) -> bool {
        clip.hold
    }

    /// The media an annotation sits on (`None`: the primary).
    pub(super) fn object_media(o: &showoff_annot::Object) -> Option<&str> {
        o.media.as_deref()
    }
}

fn even(v: f64) -> u32 {
    let v = v.round().max(2.0) as u32;
    v + (v & 1)
}

fn near(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() < 0.5
        && (a.y - b.y).abs() < 0.5
        && (a.w - b.w).abs() < 0.5
        && (a.h - b.h).abs() < 0.5
}

/// A layer moved by `offset`.
fn translate(layer: &Layer, offset: (f64, f64)) -> Layer {
    let p = |q: Point| Point::new(q.x + offset.0, q.y + offset.1);
    let r = |q: Rect| q.translate(offset.0, offset.1);
    match layer {
        Layer::Polygon {
            points,
            fill,
            stroke,
        } => Layer::Polygon {
            points: points.iter().map(|q| p(*q)).collect(),
            fill: *fill,
            stroke: *stroke,
        },
        Layer::Rect {
            rect,
            corner_radius,
            fill,
            stroke,
        } => Layer::Rect {
            rect: r(*rect),
            corner_radius: *corner_radius,
            fill: *fill,
            stroke: *stroke,
        },
        Layer::Ellipse { rect, fill, stroke } => Layer::Ellipse {
            rect: r(*rect),
            fill: *fill,
            stroke: *stroke,
        },
        Layer::Text(t) => Layer::Text(TextLayer {
            placement: match t.placement {
                TextPlacement::Left(q) => TextPlacement::Left(p(q)),
                TextPlacement::Centered(q) => TextPlacement::Centered(p(q)),
                TextPlacement::Boxed(q) => TextPlacement::Boxed(r(q)),
            },
            ..t.clone()
        }),
    }
}

/// How a prop moves after each of its keys.
fn motion_of(ease: Ease) -> Motion {
    match ease {
        Ease::Hold => Motion::Hold,
        Ease::Linear => Motion::Linear,
        _ => Motion::Curve,
    }
}

/// Break points of several props together: every key time of any of them,
/// with the most demanding motion of the props over the stretch after it.
fn merged_breaks(props: &[&[Key]]) -> Vec<(i64, Motion)> {
    let mut times: Vec<i64> = props
        .iter()
        .flat_map(|k| k.iter().map(|k| k.t_us))
        .collect();
    times.sort_unstable();
    times.dedup();
    times
        .iter()
        .map(|&t| {
            let m = props
                .iter()
                .map(|keys| {
                    // The prop's key at or before t, if t is inside its range.
                    let before = keys.iter().rposition(|k| k.t_us <= t);
                    match before {
                        Some(i) if i + 1 < keys.len() => motion_of(keys[i].ease),
                        _ => Motion::Hold,
                    }
                })
                .fold(Motion::Hold, |a, b| match (a, b) {
                    (Motion::Curve, _) | (_, Motion::Curve) => Motion::Curve,
                    (Motion::Linear, _) | (_, Motion::Linear) => Motion::Linear,
                    _ => Motion::Hold,
                });
            (t, m)
        })
        .collect()
}

/// Motion and Opacity of a drawing: `anchor` (in the drawing's own
/// coordinates) goes to `at` (frame pixels) and the drawing is scaled by
/// `scale` (media to frame), with its animated props on top. Scale and
/// rotation pivot on the anchor.
fn animate(
    unit: &mut Unit,
    keys: &BTreeMap<String, Vec<Key>>,
    anchor: Point,
    at: Point,
    scale: f64,
    own_opacity: f64,
) {
    let get = |name: &str| keys.get(name).map(Vec::as_slice).filter(|k| !k.is_empty());
    let eval = |k: Option<&[Key]>, t: i64, rest: f64| {
        k.and_then(|k| showoff_annot::evaluate(k, t))
            .unwrap_or(rest)
    };
    unit.statics.push(ParamSet {
        effect: "motion",
        param: "anchor",
        value: Val::V(anchor.x, anchor.y),
    });
    unit.statics.push(ParamSet {
        effect: "motion",
        param: "position",
        value: Val::V(at.x, at.y),
    });
    let (x, y) = (get("x"), get("y"));
    if x.is_some() || y.is_some() {
        let parts: Vec<&[Key]> = [x, y].into_iter().flatten().collect();
        unit.keys.push(ParamKeys {
            effect: "motion",
            param: "position",
            keys: sample_keys(&merged_breaks(&parts), |t| {
                Val::V(
                    at.x + scale * eval(x, t, 0.0),
                    at.y + scale * eval(y, t, 0.0),
                )
            }),
        });
    }
    match get("scale") {
        Some(s) => unit.keys.push(ParamKeys {
            effect: "motion",
            param: "scale",
            keys: sample_keys(&merged_breaks(&[s]), |t| {
                Val::F(eval(Some(s), t, 1.0) * scale * 100.0)
            }),
        }),
        None if (scale - 1.0).abs() > 1e-9 => unit.statics.push(ParamSet {
            effect: "motion",
            param: "scale",
            value: Val::F(scale * 100.0),
        }),
        None => {}
    }
    if let Some(r) = get("rotation") {
        unit.keys.push(ParamKeys {
            effect: "motion",
            param: "rotation",
            keys: sample_keys(&merged_breaks(&[r]), |t| Val::F(eval(Some(r), t, 0.0))),
        });
    }
    if let Some(o) = get("opacity") {
        unit.keys.push(ParamKeys {
            effect: "opacity",
            param: "opacity",
            keys: sample_keys(&merged_breaks(&[o]), |t| {
                Val::F((eval(Some(o), t, 1.0) * own_opacity).clamp(0.0, 1.0) * 100.0)
            }),
        });
    }
}

/// The camera as Transform keys: at every source time the view (frame
/// pixels) is scaled to the frame and centred.
fn camera_keys(doc: &VideoDocument, frame: (u32, u32), offset: (f64, f64)) -> Vec<ParamKeys> {
    let (fw, fh) = (f64::from(frame.0), f64::from(frame.1));
    let view = |t: i64| doc.camera_at(t).translate(offset.0, offset.1);
    let keys = &doc.camera.keys;
    let breaks: Vec<(i64, Motion)> = if keys.is_empty() {
        vec![(0, Motion::Hold)]
    } else {
        keys.iter()
            .enumerate()
            .map(|(i, k)| {
                let m = match (k.ease, keys.get(i + 1)) {
                    (Ease::Hold, _) | (_, None) => Motion::Hold,
                    // A pan at one size is a straight move; anything
                    // that changes size is not (the scale is 1 / width).
                    (Ease::Linear, Some(n)) if (n.rect.w - k.rect.w).abs() < 1e-9 => Motion::Linear,
                    _ => Motion::Curve,
                };
                (k.t_us, m)
            })
            .collect()
    };
    let anchor = sample_keys(&breaks, |t| {
        let v = view(t);
        let c = v.center();
        Val::V(c.x, c.y)
    });
    let scale = sample_keys(&breaks, |t| Val::F(fw / view(t).w.max(1.0) * 100.0));
    vec![
        ParamKeys {
            effect: "transform",
            param: "anchor",
            keys: anchor,
        },
        ParamKeys {
            effect: "transform",
            param: "position",
            keys: vec![EKey {
                t_us: 0,
                value: Val::V(fw / 2.0, fh / 2.0),
                hold: false,
            }],
        },
        ParamKeys {
            effect: "transform",
            param: "scale_height",
            keys: scale.clone(),
        },
        ParamKeys {
            effect: "transform",
            param: "scale_width",
            keys: scale,
        },
    ]
}

/// Width and height of a PNG from its header.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let w = png.get(16..20)?;
    let h = png.get(20..24)?;
    Some((
        u32::from_be_bytes([w[0], w[1], w[2], w[3]]),
        u32::from_be_bytes([h[0], h[1], h[2], h[3]]),
    ))
}

/// One unit per cursor image: all share the path, opacity holds switch
/// which one shows.
fn cursor_units(cursor: &super::fx::CursorTrack, place: Place) -> Vec<Unit> {
    let (offset, k) = (place.offset, place.scale);
    let position: Vec<EKey> = cursor
        .position
        .iter()
        .map(|&(t, x, y)| EKey {
            t_us: t,
            value: Val::V(offset.0 + k * x, offset.1 + k * y),
            hold: false,
        })
        .collect();
    let first = cursor.image.first().map_or(0, |i| i.0);
    cursor
        .images
        .iter()
        .filter_map(|img| {
            let (pw, _) = png_size(&img.png)?;
            let scale = img.size_px.0 / f64::from(pw.max(1)) * f64::from(cursor.scale) * 100.0 * k;
            let mut opacity = vec![EKey {
                t_us: first.min(0) - 1,
                value: Val::F(0.0),
                hold: true,
            }];
            opacity.extend(cursor.image.iter().map(|&(t, id)| EKey {
                t_us: t,
                value: Val::F(if id == Some(img.id) { 100.0 } else { 0.0 }),
                hold: true,
            }));
            opacity.dedup_by(|b, a| a.t_us == b.t_us);
            let mut keys = vec![ParamKeys {
                effect: "opacity",
                param: "opacity",
                keys: opacity,
            }];
            if !position.is_empty() {
                keys.push(ParamKeys {
                    effect: "motion",
                    param: "position",
                    keys: position.clone(),
                });
            }
            Some(Unit {
                look: Look::Image {
                    hash: hash_bytes(&img.png),
                    png: Arc::clone(&img.png),
                },
                span: (None, None),
                statics: vec![
                    ParamSet {
                        effect: "motion",
                        param: "anchor",
                        value: Val::V(img.hotspot_px.0, img.hotspot_px.1),
                    },
                    ParamSet {
                        effect: "motion",
                        param: "scale",
                        value: Val::F(scale),
                    },
                ],
                keys,
            })
        })
        .collect()
}

/// The click ring picture: a white ring with a dark edge, premultiplied
/// nowhere (straight alpha PNG).
pub(crate) fn ring_png() -> Arc<Vec<u8>> {
    static RING: std::sync::OnceLock<Arc<Vec<u8>>> = std::sync::OnceLock::new();
    Arc::clone(RING.get_or_init(|| {
        let n = RING_PX as usize;
        let c = (n as f64 - 1.0) / 2.0;
        let outer = c - 1.0;
        let width = 5.0;
        let mut px = vec![0u8; n * n * 4];
        for y in 0..n {
            for x in 0..n {
                let d = ((x as f64 - c).powi(2) + (y as f64 - c).powi(2)).sqrt();
                // Coverage of the ring band, anti-aliased over one pixel.
                let a = ((outer - d + 0.5).clamp(0.0, 1.0))
                    * ((d - (outer - width) + 0.5).clamp(0.0, 1.0));
                let edge = ((d - (outer - 1.5)).clamp(0.0, 1.0))
                    .max(((outer - width + 1.5) - d).clamp(0.0, 1.0));
                let v = (255.0 * (1.0 - 0.75 * edge)) as u8;
                let i = (y * n + x) * 4;
                px[i] = v;
                px[i + 1] = v;
                px[i + 2] = v;
                px[i + 3] = (a * 235.0) as u8;
            }
        }
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, RING_PX, RING_PX);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            if let Ok(mut w) = enc.write_header() {
                let _ = w.write_image_data(&px);
            }
        }
        Arc::new(out)
    }))
}

/// Click rings in a few lanes: each lane is one picture moved to each of
/// its clicks, growing and fading.
fn ring_lanes(clicks: &[super::fx::ClickMark], place: Place) -> Vec<Vec<Unit>> {
    let (offset, k) = (place.offset, place.scale);
    if clicks.is_empty() {
        return Vec::new();
    }
    let mut sorted: Vec<super::fx::ClickMark> = clicks.to_vec();
    sorted.sort_by_key(|c| c.t_us);
    let mut lanes: Vec<Vec<super::fx::ClickMark>> = vec![Vec::new(); RING_LANES];
    for c in sorted {
        // The first lane whose last ring has finished, else the one that
        // finished first (that ring is cut short).
        let free = lanes
            .iter()
            .position(|l| l.last().is_none_or(|p| p.t_us + RING_US <= c.t_us));
        let lane = free.unwrap_or_else(|| {
            (0..RING_LANES)
                .min_by_key(|&i| lanes[i].last().map_or(i64::MIN, |p| p.t_us))
                .unwrap_or(0)
        });
        lanes[lane].push(c);
    }
    let png = ring_png();
    let hash = hash_bytes(&png);
    let half = f64::from(RING_PX) / 2.0;
    lanes
        .into_iter()
        .filter(|l| !l.is_empty())
        .map(|lane| {
            let mut position = Vec::new();
            let mut scale = Vec::new();
            let mut opacity = vec![EKey {
                t_us: lane[0].t_us - 1,
                value: Val::F(0.0),
                hold: true,
            }];
            for (i, c) in lane.iter().enumerate() {
                let end = lane
                    .get(i + 1)
                    .map_or(c.t_us + RING_US, |n| (c.t_us + RING_US).min(n.t_us - 1));
                position.push(EKey {
                    t_us: c.t_us,
                    value: Val::V(offset.0 + k * c.x, offset.1 + k * c.y),
                    hold: true,
                });
                let grow = sample_keys(&[(c.t_us, Motion::Curve), (end, Motion::Hold)], |t| {
                    let u = ((t - c.t_us) as f64 / RING_US as f64).clamp(0.0, 1.0);
                    let e = 1.0 - (1.0 - u).powi(3);
                    Val::F((RING_START_SCALE + (100.0 - RING_START_SCALE) * e) * k)
                });
                scale.extend(grow);
                opacity.push(EKey {
                    t_us: c.t_us,
                    value: Val::F(90.0),
                    hold: false,
                });
                opacity.push(EKey {
                    t_us: end,
                    value: Val::F(0.0),
                    hold: true,
                });
            }
            scale.dedup_by(|b, a| a.t_us == b.t_us);
            opacity.dedup_by(|b, a| a.t_us == b.t_us);
            vec![Unit {
                look: Look::Image {
                    png: Arc::clone(&png),
                    hash,
                },
                span: (None, None),
                statics: vec![ParamSet {
                    effect: "motion",
                    param: "anchor",
                    value: Val::V(half, half),
                }],
                keys: vec![
                    ParamKeys {
                        effect: "motion",
                        param: "position",
                        keys: position,
                    },
                    ParamKeys {
                        effect: "motion",
                        param: "scale",
                        keys: scale,
                    },
                    ParamKeys {
                        effect: "opacity",
                        param: "opacity",
                        keys: opacity,
                    },
                ],
            }]
        })
        .collect()
}

/// Keystroke captions, bottom centre of the frame, packed into lanes so
/// captions that overlap in time sit on different tracks.
fn keystroke_lanes(keys: &[super::fx::KeyCaption], frame: (u32, u32)) -> Vec<Vec<Unit>> {
    let (fw, fh) = (f64::from(frame.0), f64::from(frame.1));
    let size = (fh * 0.045).clamp(14.0, 96.0);
    let mut lanes: Vec<Vec<Unit>> = Vec::new();
    let mut ends: Vec<i64> = Vec::new();
    let mut sorted: Vec<&super::fx::KeyCaption> =
        keys.iter().filter(|k| k.end_us > k.t_us).collect();
    sorted.sort_by_key(|k| k.t_us);
    for k in sorted {
        let unit = Unit {
            look: Look::Drawing(Drawing {
                object: ObjectId(0),
                opacity: 1.0,
                blend: showoff_annot::lower::BlendMode::Normal,
                layers: vec![Layer::Text(TextLayer {
                    text: k.text.clone(),
                    font_size: size,
                    color: Color::rgb(255, 255, 255),
                    bold: true,
                    placement: TextPlacement::Centered(Point::new(fw / 2.0, fh - size * 1.6)),
                    plate: Some(Plate {
                        color: Color::rgba(0, 0, 0, 190),
                        padding: size * 0.35,
                        radius: size * 0.3,
                    }),
                })],
            }),
            span: (Some(k.t_us), Some(k.end_us)),
            statics: Vec::new(),
            keys: Vec::new(),
        };
        match ends.iter().position(|&e| e <= k.t_us) {
            Some(i) => {
                ends[i] = k.end_us;
                lanes[i].push(unit);
            }
            None => {
                ends.push(k.end_us);
                lanes.push(vec![unit]);
            }
        }
    }
    lanes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_picture_is_a_png() {
        let png = ring_png();
        assert_eq!(png_size(&png), Some((RING_PX, RING_PX)));
    }

    #[test]
    fn breaks_take_the_most_demanding_motion() {
        let x = [
            Key {
                t_us: 0,
                value: 0.0,
                ease: Ease::Linear,
            },
            Key {
                t_us: 10,
                value: 1.0,
                ease: Ease::Linear,
            },
        ];
        let y = [
            Key {
                t_us: 5,
                value: 0.0,
                ease: Ease::EaseIn,
            },
            Key {
                t_us: 20,
                value: 1.0,
                ease: Ease::Linear,
            },
        ];
        let b = merged_breaks(&[&x, &y]);
        assert_eq!(
            b,
            vec![
                (0, Motion::Linear),
                (5, Motion::Curve),
                (10, Motion::Curve),
                (20, Motion::Hold)
            ]
        );
    }
}
