//! The narration builder: a presenter pass over a storyboard becomes its
//! timeline (decision 6 of wave 20261201002821).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use showoff_annot::{Key, Object, ObjectId};

use crate::command::{Applied, TimelineError};
use crate::document::VideoDocument;
use crate::model::{Clip, Media, MediaKind};

type Result<T> = std::result::Result<T, TimelineError>;

/// One slide as it was on screen during the pass. Times are pass time (the
/// pass clock stops while paused, so pass time is timeline time).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    /// The slide's media id in the storyboard.
    pub media: String,
    /// When it came on screen.
    pub from_us: i64,
    /// When it left (exclusive).
    pub to_us: i64,
    /// Source time it started from (a clip slide's in point; 0 for an
    /// image).
    #[serde(default)]
    pub source_in_us: i64,
}

/// An annotation drawn live during the pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveAnnotation {
    /// The media of the slide it was drawn on (as in [`Shown::media`]).
    pub media: String,
    /// The object; its `id` and `media` are replaced, its geometry is in
    /// that media's pixels. Keys, if any, are in pass time.
    pub object: Object,
    /// Pass time the stroke began.
    pub in_us: i64,
    /// Pass time it left the screen (slide change or clear).
    pub out_us: i64,
}

/// A narration pass, as the core recorded it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NarrationTake {
    /// The microphone file, if anything was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<Media>,
    /// Pass time of the voice file's first sample (negative: the file
    /// started before the pass clock; its head is trimmed).
    #[serde(default)]
    pub voice_offset_us: i64,
    /// The slides in the order shown, not overlapping.
    pub shown: Vec<Shown>,
    /// Live annotations.
    #[serde(default)]
    pub annotations: Vec<LiveAnnotation>,
}

/// Where a showing landed: its media (maybe a new instance) and its span.
struct Showing {
    media: String,
    from: i64,
    to: i64,
    source_in: i64,
}

impl VideoDocument {
    /// The document a narration pass makes of this storyboard: every clip
    /// removed (tracks stay), each showing a clip as long as it was on
    /// screen (a later showing of the same media on a new instance), clip
    /// slides with their sound and a hold of the last frame when shown
    /// longer than they play, live annotations on their showing's media in
    /// its source time, the voice on the voice track. Pure; `narration`
    /// applies it as one step.
    pub fn build_narration(&self, take: &NarrationTake) -> Result<VideoDocument> {
        if !self.is_storyboard() {
            return Err(TimelineError::invalid("narration needs a storyboard"));
        }
        if take.shown.is_empty() {
            return Err(TimelineError::invalid("the pass showed no slide"));
        }
        let mut prev_to = 0;
        for s in &take.shown {
            if s.from_us < prev_to || s.to_us <= s.from_us || s.source_in_us < 0 {
                return Err(TimelineError::invalid(
                    "showings must be in order, not overlapping, and not empty",
                ));
            }
            prev_to = s.to_us;
            match self.media(&s.media) {
                None => return Err(TimelineError::invalid(format!("no media {}", s.media))),
                Some(m) if m.kind == MediaKind::Audio => {
                    return Err(TimelineError::invalid(format!(
                        "media {} is not a slide",
                        s.media
                    )));
                }
                _ => {}
            }
        }
        // Slide settings from the storyboard as it was planned.
        let mut plan: HashMap<String, Clip> = HashMap::new();
        for c in self.slides() {
            plan.entry(c.media.clone()).or_insert_with(|| c.clone());
        }
        let before = self.annotations.objects.clone();
        let mut doc = self.clone();
        for t in &mut doc.tracks {
            t.clips.clear();
        }
        let video_track = {
            let vi = doc.first_video_track();
            doc.tracks[vi].id
        };
        let mut out = Applied::default();
        let mut used: HashSet<String> = HashSet::new();
        let mut showings: Vec<Showing> = Vec::with_capacity(take.shown.len());
        for s in &take.shown {
            let media = doc.showing_media(&s.media, &mut used, &before);
            let m = doc
                .media(&media)
                .cloned()
                .ok_or_else(|| TimelineError::invalid(format!("no media {media}")))?;
            let planned = plan.get(&s.media);
            let dress = |c: Clip| Clip {
                notes: planned.and_then(|p| p.notes.clone()),
                fill: planned.is_some_and(|p| p.fill),
                gain_db: planned.map_or(0.0, |p| p.gain_db),
                ..c
            };
            let len = s.to_us - s.from_us;
            match m.kind {
                MediaKind::Video => {
                    let played = len.min((m.duration_us - s.source_in_us).max(0));
                    if played > 0 {
                        let targets = doc.audio_targets(&m);
                        let vid = doc.alloc();
                        let link = (!targets.is_empty()).then_some(vid);
                        let clip = Clip {
                            link,
                            ..Clip::new(
                                vid,
                                &media,
                                None,
                                s.from_us,
                                s.source_in_us,
                                s.source_in_us + played,
                            )
                        };
                        doc.push_clip(video_track, dress(clip))?;
                        out.touch(vid);
                        for (stream, track) in targets {
                            let aid = doc.alloc();
                            let gain = planned
                                .and_then(|p| {
                                    p.link.and_then(|l| {
                                        self.tracks
                                            .iter()
                                            .flat_map(|t| t.clips.iter())
                                            .find(|c| c.link == Some(l) && c.stream == Some(stream))
                                            .map(|c| c.gain_db)
                                    })
                                })
                                .unwrap_or(0.0);
                            let audio = Clip {
                                link,
                                gain_db: gain,
                                ..Clip::new(
                                    aid,
                                    &media,
                                    Some(stream),
                                    s.from_us,
                                    s.source_in_us,
                                    s.source_in_us + played,
                                )
                            };
                            doc.push_clip(track, audio)?;
                        }
                    }
                    if len > played {
                        let hid = doc.alloc();
                        let hold = Clip {
                            hold: true,
                            ..Clip::new(
                                hid,
                                &media,
                                None,
                                s.from_us + played,
                                s.source_in_us + played,
                                s.source_in_us + len,
                            )
                        };
                        let hold = if played > 0 { hold } else { dress(hold) };
                        doc.push_clip(video_track, hold)?;
                    }
                }
                _ => {
                    let id = doc.alloc();
                    let clip = Clip::new(
                        id,
                        &media,
                        None,
                        s.from_us,
                        s.source_in_us,
                        s.source_in_us + len,
                    );
                    doc.push_clip(video_track, dress(clip))?;
                }
            }
            showings.push(Showing {
                media,
                from: s.from_us,
                to: s.to_us,
                source_in: s.source_in_us,
            });
        }
        for a in &take.annotations {
            let mine: Vec<(usize, &Shown)> = take
                .shown
                .iter()
                .enumerate()
                .filter(|(_, s)| s.media == a.media)
                .collect();
            let Some(&(first, _)) = mine.first() else {
                return Err(TimelineError::invalid(format!(
                    "a live annotation is on media {}, which was not shown",
                    a.media
                )));
            };
            let i = mine
                .iter()
                .find(|(_, s)| s.from_us <= a.in_us && a.in_us < s.to_us)
                .or_else(|| mine.iter().rev().find(|(_, s)| s.from_us <= a.in_us))
                .map_or(first, |&(i, _)| i);
            let sh = &showings[i];
            let in_t = a.in_us.clamp(sh.from, sh.to - 1);
            let out_t = a.out_us.clamp(in_t + 1, sh.to);
            let to_source = |t: i64| sh.source_in + (t - sh.from);
            let mut o = a.object.clone();
            o.id = ObjectId(doc.alloc());
            o.media = Some(sh.media.clone());
            o.in_us = Some(to_source(in_t));
            o.out_us = Some(to_source(out_t));
            for keys in o.keys.values_mut() {
                for k in keys.iter_mut() {
                    *k = Key {
                        t_us: to_source(k.t_us),
                        ..*k
                    };
                }
            }
            out.touch(o.id.0);
            doc.annotations.objects.push(o);
        }
        if let Some(v) = &take.voice {
            doc.register_take(v)?;
            let (start, source_in) = if take.voice_offset_us >= 0 {
                (take.voice_offset_us, 0)
            } else {
                (0, -take.voice_offset_us)
            };
            if source_in < v.duration_us {
                let ti = doc.voice_track_index();
                let track = doc.tracks[ti].id;
                let stream = v.audio_streams().next().map(|s| s.index);
                let id = doc.alloc();
                doc.push_clip(
                    track,
                    Clip::new(id, &v.id, stream, start, source_in, v.duration_us),
                )?;
            }
        }
        doc.annotations.next_id = doc.annotations.next_id.max(doc.next_id);
        doc.sort_clips();
        Ok(doc)
    }

    /// The media a showing of `media` uses: itself the first time, a new
    /// instance (with copies of the annotations it had before the pass)
    /// every later time.
    fn showing_media(
        &mut self,
        media: &str,
        used: &mut HashSet<String>,
        before: &[Object],
    ) -> String {
        if used.insert(media.to_string()) {
            return media.to_string();
        }
        let Some(m) = self.media(media).cloned() else {
            return media.to_string();
        };
        let root = m.root().to_string();
        let id = self.instance_id(&root);
        self.media.push(Media {
            id: id.clone(),
            instance_of: Some(root),
            ..m
        });
        let primary = self.primary.clone();
        for o in before {
            let on = o.media.as_deref().or(primary.as_deref());
            if on == Some(media) {
                let mut copy = o.clone();
                copy.id = ObjectId(self.alloc());
                copy.media = Some(id.clone());
                self.annotations.objects.push(copy);
            }
        }
        id
    }

    pub(crate) fn push_clip(&mut self, track: u64, clip: Clip) -> Result<()> {
        let t = self
            .tracks
            .iter_mut()
            .find(|t| t.id == track)
            .ok_or(TimelineError::UnknownTrack { id: track })?;
        t.clips.push(clip);
        Ok(())
    }
}
