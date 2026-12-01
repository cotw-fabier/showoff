//! Property tests over random edit sequences: no overlaps, linked clips
//! aligned, ripple closes exactly the gap, keyframes untouched, time maps
//! round-trip. Every M3 property runs on a one-recording document and on one
//! with several media (a recording, an image and a video slide with sound,
//! a voice take, annotations on three media). M4 properties follow.

#![allow(clippy::unwrap_used, clippy::type_complexity)]

use std::collections::BTreeMap;

use proptest::prelude::*;
use showoff_timeline::*;

const LEN: i64 = 20_000_000;

fn doc() -> VideoDocument {
    let media = Media::recording("recording.mp4", LEN, 1920, 1080, true, true);
    let mut d = VideoDocument::new_for_recording(
        media,
        RecordingTracks {
            scale: 2.0,
            markers_us: vec![1_000_000],
        },
        CursorSettings::default(),
    );
    // Something to keep unchanged: an annotation with timing and keys, and camera keys.
    d.apply(&serde_json::from_str(
        r#"{"op":"annot","command":{"kind":"add","shape":{"kind":"step","center":{"x":5,"y":5}}},
            "in_us":1000000,"out_us":9000000,"keys":{"x":[{"t_us":0,"value":0},{"t_us":5000000,"value":40}]}}"#,
    )
    .unwrap())
    .unwrap();
    d.apply(&serde_json::from_str(
        r#"{"op":"keys","target":"camera","keys":[{"t_us":3000000,"rect":{"x":0,"y":0,"w":960,"h":540}},
            {"t_us":6000000,"rect":{"x":0,"y":0,"w":1920,"h":1080},"auto":true}]}"#,
    )
    .unwrap())
    .unwrap();
    d
}

/// The recording with an image slide and a video slide (with sound)
/// appended, a voice take, and annotations on the image and the video too.
fn doc_many() -> VideoDocument {
    let mut d = doc();
    d.apply(&VideoCommand::AddMedia {
        media: vec![
            Media::image("img", "media/img.png", 3000, 2000),
            Media::video("vid", "media/vid.mp4", 4_000_000, 1280, 720, &[2]),
        ],
        at_index: None,
        image_us: None,
    })
    .unwrap();
    d.apply(&VideoCommand::PlaceVoice {
        media: Media::voice("voice-1", "media/voice-1.m4a", 6_000_000),
        at_us: 2_000_000,
        overwrite: true,
        track: None,
    })
    .unwrap();
    for (media, i, o) in [("img", 1_000_000, 4_000_000), ("vid", 500_000, 3_500_000)] {
        d.apply(&serde_json::from_str(&format!(
            r#"{{"op":"annot","media":"{media}","command":{{"kind":"add","shape":{{"kind":"rectangle","rect":{{"x":10,"y":10,"w":50,"h":40}}}}}},
                "in_us":{i},"out_us":{o},"keys":{{"opacity":[{{"t_us":{i},"value":0}},{{"t_us":{o},"value":1}}]}}}}"#
        ))
        .unwrap())
        .unwrap();
    }
    d
}

/// One source microsecond spans 1 / speed timeline microseconds: the
/// widest of the clips of `media` under `t`.
fn tolerance(d: &VideoDocument, media: &str, t: i64) -> i64 {
    d.clips_at(t)
        .into_iter()
        .filter(|(_, c)| c.media == media)
        .map(|(_, c)| (1.0 / c.speed).ceil() as i64)
        .max()
        .unwrap()
}

fn docs() -> impl Strategy<Value = VideoDocument> {
    prop_oneof![Just(doc()), Just(doc_many())]
}

/// A timeline edit with clip choices as indexes into the current clips.
#[derive(Debug, Clone)]
enum Op {
    Trim {
        pick: usize,
        out: bool,
        to: i64,
        ripple: bool,
    },
    Split {
        at: i64,
        pick: Option<usize>,
    },
    Delete {
        pick: usize,
        ripple: bool,
    },
    Move {
        pick: usize,
        by: i64,
    },
    Speed {
        pick: usize,
        speed: f64,
        ripple: bool,
    },
}

fn op() -> impl Strategy<Value = Op> {
    let t = -1_000_000i64..LEN * 2;
    // Weighted so that sequences rarely delete everything.
    prop_oneof![
        3 => (any::<usize>(), any::<bool>(), t.clone(), any::<bool>()).prop_map(
            |(pick, out, to, ripple)| Op::Trim {
                pick,
                out,
                to,
                ripple
            }
        ),
        4 => (t.clone(), proptest::option::of(any::<usize>()))
            .prop_map(|(at, pick)| Op::Split { at, pick }),
        1 => (any::<usize>(), any::<bool>()).prop_map(|(pick, ripple)| Op::Delete { pick, ripple }),
        2 => (any::<usize>(), -5_000_000i64..5_000_000).prop_map(|(pick, by)| Op::Move { pick, by }),
        2 => (
            any::<usize>(),
            prop_oneof![
                Just(0.25),
                Just(0.5),
                Just(1.0),
                Just(1.5),
                Just(2.0),
                Just(3.0),
                Just(4.0),
                0.25f64..4.0
            ],
            any::<bool>()
        )
            .prop_map(|(pick, speed, ripple)| Op::Speed {
                pick,
                speed,
                ripple
            }),
    ]
}

fn all_clips(d: &VideoDocument) -> Vec<ClipId> {
    d.tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.id))
        .collect()
}

fn to_command(d: &VideoDocument, op: &Op, linked: bool) -> Option<VideoCommand> {
    let clips = all_clips(d);
    let pick = |i: usize| clips.get(i % clips.len().max(1)).copied();
    Some(match *op {
        Op::Trim {
            pick: p,
            out,
            to,
            ripple,
        } => VideoCommand::Trim {
            clip: pick(p)?,
            edge: if out { Edge::Out } else { Edge::In },
            to_us: to,
            ripple,
            linked,
        },
        Op::Split { at, pick: p } => VideoCommand::Split {
            at_us: at,
            clips: match p {
                Some(p) => Some(vec![pick(p)?]),
                None => None,
            },
            linked,
        },
        Op::Delete { pick: p, ripple } => VideoCommand::Delete {
            clips: vec![pick(p)?],
            ripple,
            linked,
        },
        Op::Move { pick: p, by } => {
            let id = pick(p)?;
            let start = d.clip(id)?.1.start_us;
            VideoCommand::Move {
                clip: id,
                start_us: start + by,
                linked,
            }
        }
        Op::Speed {
            pick: p,
            speed,
            ripple,
        } => VideoCommand::Speed {
            clips: vec![pick(p)?],
            speed,
            ripple,
            linked,
        },
    })
}

fn no_overlaps(d: &VideoDocument) -> Result<(), TestCaseError> {
    for t in &d.tracks {
        for w in t.clips.windows(2) {
            prop_assert!(
                w[0].end_us() <= w[1].start_us,
                "overlap in track {}: {:?}",
                t.id,
                w
            );
        }
        for c in &t.clips {
            let m = d.media(&c.media).unwrap();
            let end_ok = m.kind == MediaKind::Image || c.hold || c.source_out_us <= m.duration_us;
            prop_assert!(c.start_us >= 0 && c.len_us() >= 1 && c.source_in_us >= 0 && end_ok);
        }
    }
    Ok(())
}

/// Every link group: one clip per stream of its media (the picture and
/// each audio stream), each on its own track, all with the same placement.
fn linked_aligned(d: &VideoDocument) -> Result<(), TestCaseError> {
    let mut groups: BTreeMap<u64, Vec<(TrackId, &Clip)>> = BTreeMap::new();
    for t in &d.tracks {
        for c in &t.clips {
            if let Some(l) = c.link {
                groups.entry(l).or_default().push((t.id, c));
            }
        }
    }
    for (l, g) in groups {
        let media = d.media(&g[0].1.media).unwrap();
        prop_assert_eq!(
            g.len(),
            1 + media.audio_streams().count(),
            "group {} lost a member",
            l
        );
        let tracks: std::collections::HashSet<TrackId> = g.iter().map(|(t, _)| *t).collect();
        prop_assert_eq!(
            tracks.len(),
            g.len(),
            "group {} has two clips on a track",
            l
        );
        let g: Vec<&Clip> = g.into_iter().map(|(_, c)| c).collect();
        let a = g[0];
        for c in &g[1..] {
            prop_assert_eq!(
                (c.start_us, c.source_in_us, c.source_out_us, c.speed),
                (a.start_us, a.source_in_us, a.source_out_us, a.speed),
                "group {} drifted",
                l
            );
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1000, ..ProptestConfig::default() })]

    /// No sequence of edits, linked or not, ever leaves an overlap or an
    /// inconsistent document, and none changes annotations, camera keys or
    /// markers.
    #[test]
    fn edits_never_overlap_and_never_move_keys(base in docs(), ops in proptest::collection::vec((op(), any::<bool>()), 1..25)) {
        let mut d = base.clone();
        let (annots, camera, markers) = (d.annotations.clone(), d.camera.clone(), d.markers.clone());
        for (op, linked) in &ops {
            let Some(c) = to_command(&d, op, *linked) else { continue };
            match d.apply(&c) {
                Ok(_) => {}
                Err(TimelineError::Overlap { .. }) => {}
                Err(TimelineError::Invalid { reason }) => {
                    prop_assert!(!reason.contains("inconsistent"), "{:?}: {}", c, reason);
                }
                Err(e) => prop_assert!(false, "{:?}: {:?}", c, e),
            }
            no_overlaps(&d)?;
            d.check().map_err(TestCaseError::fail)?;
        }
        prop_assert_eq!(&d.annotations, &annots);
        prop_assert_eq!(&d.camera, &camera);
        prop_assert_eq!(&d.markers, &markers);
    }

    /// With linked edits only, every track of the recording stays aligned.
    #[test]
    fn linked_edits_keep_tracks_aligned(base in docs(), ops in proptest::collection::vec(op(), 1..25)) {
        let mut d = base.clone();
        for op in &ops {
            let Some(c) = to_command(&d, op, true) else { continue };
            let _ = d.apply(&c);
            linked_aligned(&d)?;
        }
    }

    /// Ripple delete moves every later clip on the tracks it touches left by
    /// exactly the deleted length, and nothing else.
    #[test]
    fn ripple_delete_closes_exactly_the_gap(base in docs(),
        ops in proptest::collection::vec((op(), any::<bool>()), 0..12),
        pick in any::<usize>(),
        linked in any::<bool>(),
    ) {
        let mut d = base.clone();
        for (op, l) in &ops {
            if let Some(c) = to_command(&d, op, *l) { let _ = d.apply(&c); }
        }
        let clips = all_clips(&d);
        if clips.is_empty() {
            return Ok(());
        }
        let id = clips[pick % clips.len()];
        let gone: Vec<ClipId> = if linked { d.linked(id) } else { vec![id] };
        let before = d.clone();
        d.apply(&VideoCommand::Delete { clips: vec![id], ripple: true, linked }).unwrap();
        // The ripple on each track that lost a clip.
        let mut shift: BTreeMap<ClipId, i64> = BTreeMap::new();
        let mut rippled: std::collections::HashSet<TrackId> = std::collections::HashSet::new();
        for tb in &before.tracks {
            let removed: Vec<&Clip> = tb.clips.iter().filter(|c| gone.contains(&c.id)).collect();
            if removed.is_empty() {
                continue;
            }
            rippled.insert(tb.id);
            for c in tb.clips.iter().filter(|c| !gone.contains(&c.id)) {
                let s: i64 = removed.iter().filter(|r| c.start_us >= r.end_us()).map(|r| r.len_us()).sum();
                shift.insert(c.id, s);
            }
        }
        // Elsewhere, a linked delete carries partners of rippled clips along,
        // unless that collides (then they stay, as in M3).
        let expect = |follow: bool| -> BTreeMap<ClipId, (i64, i64, i64)> {
            let mut m = BTreeMap::new();
            for tb in &before.tracks {
                for c in tb.clips.iter().filter(|c| !gone.contains(&c.id)) {
                    let s = if rippled.contains(&tb.id) {
                        shift[&c.id]
                    } else if follow {
                        before.linked(c.id).iter().find_map(|p| shift.get(p).copied()).unwrap_or(0)
                    } else {
                        0
                    };
                    m.insert(c.id, (c.start_us - s, c.source_in_us, c.source_out_us));
                }
            }
            m
        };
        let got: BTreeMap<ClipId, (i64, i64, i64)> = d
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| (c.id, (c.start_us, c.source_in_us, c.source_out_us))))
            .collect();
        let diff = |e: &BTreeMap<ClipId, (i64, i64, i64)>| -> Vec<(ClipId, (i64, i64, i64), (i64, i64, i64))> {
            got.iter().filter(|(k, v)| e.get(k) != Some(v)).map(|(k, v)| (*k, *v, e.get(k).copied().unwrap_or_default())).collect()
        };
        prop_assert!(got == expect(linked) || got == expect(false), "ripple moved the wrong clips: deleted {:?}, {:?} / {:?}", gone, diff(&expect(linked)), diff(&expect(false)));
    }

    /// Splitting keeps every source microsecond exactly once and never grows
    /// the timeline.
    #[test]
    fn split_keeps_the_source(base in docs(), ops in proptest::collection::vec((op(), any::<bool>()), 0..10), at in 0i64..LEN * 2) {
        let mut d = base.clone();
        for (op, l) in &ops {
            if let Some(c) = to_command(&d, op, *l) { let _ = d.apply(&c); }
        }
        let before = d.clone();
        d.apply(&VideoCommand::Split { at_us: at, clips: None, linked: true }).unwrap();
        for (tb, ta) in before.tracks.iter().zip(&d.tracks) {
            let src = |t: &Track| t.clips.iter().map(|c| c.source_out_us - c.source_in_us).sum::<i64>();
            prop_assert_eq!(src(tb), src(ta));
            prop_assert!(ta.end_us() <= tb.end_us());
        }
        prop_assert!(d.duration_us() <= before.duration_us());
    }

    /// timeline -> source -> timeline comes back within 1 / speed microseconds, and
    /// source -> timeline -> source within the clip's speed.
    #[test]
    fn time_maps_round_trip(base in docs(), ops in proptest::collection::vec((op(), any::<bool>()), 0..15), probes in proptest::collection::vec(0i64..LEN * 2, 20)) {
        let mut d = base.clone();
        for (op, l) in &ops {
            if let Some(c) = to_command(&d, op, *l) { let _ = d.apply(&c); }
        }
        for &t in &probes {
            if let Some(s) = d.timeline_to_source(t) {
                let back = d.source_to_timeline(s);
                // One source microsecond spans 1 / speed timeline microseconds.
                let tol = tolerance(&d, d.primary.as_deref().unwrap(), t);
                prop_assert!(back.iter().any(|&b| (b - t).abs() <= tol), "t {} -> s {} -> {:?}", t, s, back);
            }
            let s = t / 2;
            for b in d.source_to_timeline(s) {
                // Some clip under b plays s (within its speed).
                let ok = d.clips_at(b).iter().any(|(_, c)| {
                    Some(&c.media) == d.primary.as_ref() && (c.source_at(b) - s).abs() <= c.speed.ceil() as i64
                });
                prop_assert!(ok, "s {} -> t {}", s, b);
            }
        }
        // The same for every media, through the generalised maps.
        for m in d.media.iter().map(|m| m.id.clone()) {
            for &t in &probes {
                if let Some(s) = d.timeline_to_source_in(&m, t) {
                    let tol = tolerance(&d, &m, t);
                    let back = d.source_to_timeline_in(&m, s);
                    prop_assert!(back.iter().any(|&b| (b - t).abs() <= tol), "{} t {} -> s {} -> {:?}", m, t, s, back);
                }
            }
        }
        // Every timeline time inside a video clip maps to a source time
        // (with no video left, the audio clips carry the timing).
        let has_video = d.tracks.iter().any(|t| {
            t.kind == TrackKind::Video && t.clips.iter().any(|c| Some(&c.media) == d.primary.as_ref())
        });
        for &t in &probes {
            if has_video {
                let primary = d.clip_at(t).filter(|(_, c)| Some(&c.media) == d.primary.as_ref());
                prop_assert_eq!(primary.is_some(), d.timeline_to_source(t).is_some());
            }
            if let Some((_, c)) = d.clip_at(t) {
                prop_assert!(d.timeline_to_source_in(&c.media, t).is_some());
            }
        }
    }

    /// Undo after any sequence returns to the start; redo to the end.
    #[test]
    fn undo_and_redo_restore_exactly(base in docs(), ops in proptest::collection::vec((op(), any::<bool>()), 1..15)) {
        let start = base.clone();
        let mut h = History::new(start.clone());
        for (op, l) in &ops {
            if let Some(c) = to_command(h.document(), op, *l) { let _ = h.apply(&c); }
        }
        let end = h.document().clone();
        while h.undo() {}
        let mut s = start.clone();
        s.next_id = h.document().next_id;
        s.annotations.next_id = h.document().annotations.next_id;
        prop_assert_eq!(h.document(), &s);
        while h.redo() {}
        prop_assert_eq!(&h.document().tracks, &end.tracks);
    }
}

// ---------------------------------------------------------------- M4

/// The clip of a track under `t`: its media and source time there.
fn sample(t: &Track, at: i64) -> Option<(String, i64)> {
    t.clip_at(at).map(|c| (c.media.clone(), c.source_at(at)))
}

/// Every annotation shows exactly inside its timeline spans (a few
/// microseconds of rounding at the edges aside).
fn visibility_matches_spans(d: &VideoDocument, probes: &[i64]) -> Result<(), TestCaseError> {
    for o in &d.annotations.objects {
        let spans = d.annotation_span(o.id);
        for &t in probes {
            let near_edge = spans
                .iter()
                .any(|&(a, b)| (t - a).abs() <= 4 || (t - b).abs() <= 4);
            // With no video of the media left, several audio clips of it under
            // `t` may disagree (unlinked edits); the topmost decides what
            // shows, the spans cover them all.
            let m = d.annotation_media(o.id).unwrap();
            let under: Vec<_> = d
                .clips_at(t)
                .into_iter()
                .filter(|(_, c)| c.media == m)
                .collect();
            let ambiguous =
                under.len() > 1 && under.iter().all(|(tr, _)| tr.kind == TrackKind::Audio);
            if near_edge || ambiguous {
                continue;
            }
            let inside = spans.iter().any(|&(a, b)| a <= t && t < b);
            let shown = d.visible_annotations(t).contains(&o.id);
            prop_assert_eq!(
                inside,
                shown,
                "annotation {} at {}: spans {:?}",
                o.id.0,
                t,
                spans
            );
        }
    }
    Ok(())
}

/// The pool new storyboards are made from: two images, a video with sound,
/// a silent video.
fn pool() -> Vec<Media> {
    vec![
        Media::image("a", "media/a.png", 1920, 1080),
        Media::image("b", "media/b.png", 1080, 1920),
        Media::video("v", "media/v.mp4", 3_000_000, 1280, 720, &[2]),
        Media::video("w", "media/w.mp4", 1_500_000, 640, 480, &[]),
    ]
}

fn storyboard() -> VideoDocument {
    let p = pool();
    let mut d = VideoDocument::new_storyboard(
        p.clone(),
        storyboard_output(&p),
        StoryboardDefaults::default(),
    );
    d.apply(&VideoCommand::PlaceVoice {
        media: Media::voice("voice-1", "media/voice-1.m4a", 4_000_000),
        at_us: 1_000_000,
        overwrite: true,
        track: None,
    })
    .unwrap();
    for (m, i, o) in [
        ("a", 1_000_000, 3_000_000),
        ("v", 0, 2_000_000),
        ("w", 500_000, 1_000_000),
    ] {
        d.apply(&serde_json::from_str(&format!(
            r#"{{"op":"annot","media":"{m}","command":{{"kind":"add","shape":{{"kind":"step","center":{{"x":5,"y":5}}}}}},"in_us":{i},"out_us":{o}}}"#
        ))
        .unwrap())
        .unwrap();
    }
    d
}

#[derive(Debug, Clone)]
enum SlideOp {
    Reorder {
        pick: usize,
        index: u32,
    },
    Add {
        pick: usize,
        at: Option<u32>,
        image_us: i64,
    },
    Remove {
        pick: usize,
    },
    Duration {
        pick: usize,
        us: i64,
    },
    Notes {
        pick: usize,
        text: Option<String>,
    },
    Fill {
        pick: usize,
        fill: bool,
    },
}

fn slide_op() -> impl Strategy<Value = SlideOp> {
    prop_oneof![
        3 => (any::<usize>(), 0u32..8).prop_map(|(pick, index)| SlideOp::Reorder { pick, index }),
        2 => (any::<usize>(), proptest::option::of(0u32..8), 1_000i64..8_000_000)
            .prop_map(|(pick, at, image_us)| SlideOp::Add { pick, at, image_us }),
        1 => any::<usize>().prop_map(|pick| SlideOp::Remove { pick }),
        2 => (any::<usize>(), 1_000i64..8_000_000).prop_map(|(pick, us)| SlideOp::Duration { pick, us }),
        1 => (any::<usize>(), proptest::option::of("[a-z ]{0,12}")).prop_map(|(pick, text)| SlideOp::Notes { pick, text }),
        1 => (any::<usize>(), any::<bool>()).prop_map(|(pick, fill)| SlideOp::Fill { pick, fill }),
    ]
}

fn slide_command(d: &VideoDocument, op: &SlideOp) -> Option<VideoCommand> {
    let slides: Vec<ClipId> = d.tracks[0].clips.iter().map(|c| c.id).collect();
    let pick = |i: usize| slides.get(i % slides.len().max(1)).copied();
    Some(match op {
        SlideOp::Reorder { pick: p, index } => VideoCommand::Reorder {
            clip: pick(*p)?,
            index: *index,
        },
        SlideOp::Add {
            pick: p,
            at,
            image_us,
        } => VideoCommand::AddMedia {
            media: vec![pool()[p % 4].clone()],
            at_index: *at,
            image_us: Some(*image_us),
        },
        SlideOp::Remove { pick: p } => VideoCommand::RemoveSlide { clip: pick(*p)? },
        SlideOp::Duration { pick: p, us } => VideoCommand::SlideDuration {
            clip: pick(*p)?,
            duration_us: *us,
        },
        SlideOp::Notes { pick: p, text } => VideoCommand::Notes {
            clip: pick(*p)?,
            notes: text.clone(),
        },
        SlideOp::Fill { pick: p, fill } => VideoCommand::Fill {
            clip: pick(*p)?,
            fill: *fill,
        },
    })
}

/// A random pass: (pool index, length, gap before, source in for a video).
fn pass() -> impl Strategy<Value = Vec<(usize, i64, i64, i64)>> {
    proptest::collection::vec(
        (
            0usize..4,
            1i64..5_000_000,
            prop_oneof![3 => Just(0i64), 1 => 0i64..500_000],
            0i64..4_000_000,
        ),
        1..10,
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1000, ..ProptestConfig::default() })]

    /// A voice take overwrites what lies under it on its track and nothing
    /// else: no clip anywhere moves, and outside its range every track plays
    /// exactly what it played before.
    #[test]
    fn overwrite_never_ripples(
        base in docs(),
        ops in proptest::collection::vec((op(), any::<bool>()), 0..8),
        takes in proptest::collection::vec((0i64..30_000_000, 1_000i64..8_000_000, any::<bool>()), 1..8),
        probes in proptest::collection::vec(0i64..40_000_000, 40),
    ) {
        let mut d = base.clone();
        for (op, l) in &ops {
            if let Some(c) = to_command(&d, op, *l) { let _ = d.apply(&c); }
        }
        for (n, &(at, len, overwrite)) in takes.iter().enumerate() {
            let before = d.clone();
            let id = format!("take-{n}");
            let r = d.apply(&VideoCommand::PlaceVoice {
                media: Media::voice(&id, &format!("media/{id}.m4a"), len),
                at_us: at,
                overwrite,
                track: None,
            });
            match r {
                Ok(_) => {}
                Err(TimelineError::Overlap { .. }) if !overwrite => {
                    prop_assert_eq!(&d, &before);
                    continue;
                }
                Err(e) => { prop_assert!(false, "{:?}", e); }
            }
            no_overlaps(&d)?;
            let vi = d.tracks.iter().position(|t| t.role == Some(AudioRole::Voice)).unwrap();
            for (i, t) in d.tracks.iter().enumerate() {
                if i == vi { continue; }
                prop_assert_eq!(Some(t), before.tracks.iter().find(|b| b.id == t.id));
            }
            let after = &d.tracks[vi];
            let old = before.tracks.iter().find(|t| t.id == after.id);
            for &t in &probes {
                let now = sample(after, t);
                if (at..at + len).contains(&t) {
                    prop_assert_eq!(now, Some((id.clone(), t - at)));
                } else {
                    let was = old.and_then(|o| sample(o, t));
                    match (&was, &now) {
                        (Some((m0, s0)), Some((m1, s1))) => {
                            prop_assert_eq!(m0, m1);
                            prop_assert!((s0 - s1).abs() <= 4, "t {}: {:?} -> {:?}", t, was, now);
                        }
                        // A piece under 1 ms is dropped; nothing appears from nowhere.
                        (Some(_), None) => {
                            let c = old.unwrap().clip_at(t).unwrap();
                            let near = (t - at).abs() < MIN_CLIP_US + 4 || (t - (at + len)).abs() < MIN_CLIP_US + 4
                                || c.start_us >= at - 4 || c.end_us() <= at + len + 4;
                            prop_assert!(near, "t {} lost its clip", t);
                        }
                        (None, Some(_)) => prop_assert!(false, "t {} gained a clip", t),
                        (None, None) => {}
                    }
                }
            }
        }
    }

    /// Slide edits on a storyboard keep the slides end to end from 0, every
    /// video slide's sound with it, the voice and every annotation where
    /// they were, and visibility equal to the annotation spans.
    #[test]
    fn slide_edits_keep_the_storyboard_whole(
        ops in proptest::collection::vec(slide_op(), 1..20),
        probes in proptest::collection::vec(0i64..40_000_000, 30),
    ) {
        let mut d = storyboard();
        let (annots, voice) = (d.annotations.clone(), d.voice_track().unwrap().clone());
        for op in &ops {
            let Some(c) = slide_command(&d, op) else { continue };
            let before = d.clone();
            match d.apply(&c) {
                Ok(_) => {}
                Err(TimelineError::Invalid { reason }) => {
                    prop_assert!(!reason.contains("inconsistent"), "{:?}: {}", c, reason);
                    prop_assert_eq!(&d, &before);
                }
                Err(e) => prop_assert!(false, "{:?}: {:?}", c, e),
            }
            let mut t = 0;
            for c in &d.tracks[0].clips {
                prop_assert_eq!(c.start_us, t, "slides are not end to end: {:?}", d.tracks[0].clips);
                t = c.end_us();
            }
            linked_aligned(&d)?;
            prop_assert_eq!(&d.annotations, &annots);
            prop_assert_eq!(d.voice_track().unwrap(), &voice);
        }
        visibility_matches_spans(&d, &probes)?;
    }

    /// Visibility equals the annotation spans on any media after any edits.
    #[test]
    fn visibility_matches_annotation_spans(
        base in docs(),
        ops in proptest::collection::vec((op(), any::<bool>()), 0..15),
        probes in proptest::collection::vec(0i64..40_000_000, 30),
    ) {
        let mut d = base.clone();
        for (op, l) in &ops {
            if let Some(c) = to_command(&d, op, *l) { let _ = d.apply(&c); }
        }
        visibility_matches_spans(&d, &probes)?;
    }

    /// A narration pass: each showing becomes clips exactly as long as it
    /// was on screen, at its pass time; every showing has its own media (a
    /// revisit a new instance of the same file); each live annotation lands
    /// on its showing with its in and out; the voice lines up with pass
    /// time; and the whole pass is one undo step.
    #[test]
    fn narration_lengths_instances_and_annotations(
        shown in pass(),
        annots in proptest::collection::vec((any::<usize>(), 0.0f64..1.0, 0.0f64..1.5), 0..8),
        offset in -1_000_000i64..1_000_000,
        voice_len in 1_000i64..60_000_000,
    ) {
        let plan = storyboard();
        let p = pool();
        let mut t = 0;
        let mut take = NarrationTake { voice: None, voice_offset_us: offset, shown: vec![], annotations: vec![] };
        for &(i, len, gap, sin) in &shown {
            t += gap;
            let m = &p[i];
            let source_in = if m.kind == MediaKind::Video { sin % m.duration_us } else { 0 };
            take.shown.push(Shown { media: m.id.clone(), from_us: t, to_us: t + len, source_in_us: source_in });
            t += len;
        }
        for &(k, a, b) in &annots {
            let s = &take.shown[k % take.shown.len()];
            let len = s.to_us - s.from_us;
            let in_us = s.from_us + ((len as f64) * a) as i64;
            let out_us = in_us + 1 + ((len as f64) * b) as i64;
            let object = plan.annotations.objects[0].clone();
            take.annotations.push(LiveAnnotation { media: s.media.clone(), object, in_us: in_us.min(s.to_us - 1), out_us });
        }
        take.voice = Some(Media::voice("pass", "media/pass.m4a", voice_len));
        let mut h = History::new(plan.clone());
        h.apply(&VideoCommand::Narration { take: take.clone() }).unwrap();
        let d = h.document().clone();
        d.check().map_err(TestCaseError::fail)?;
        let video = &d.tracks[0].clips;
        let mut seen = std::collections::HashSet::new();
        let mut first_use = std::collections::HashSet::new();
        let mut owner = vec![];
        for s in &take.shown {
            let mine: Vec<&Clip> = video.iter().filter(|c| c.start_us >= s.from_us && c.start_us < s.to_us).collect();
            prop_assert!(!mine.is_empty());
            // Clip lengths equal the time shown, end to end from `from`.
            let total: i64 = mine.iter().map(|c| c.len_us()).sum();
            prop_assert_eq!(total, s.to_us - s.from_us);
            prop_assert_eq!(mine[0].start_us, s.from_us);
            for w in mine.windows(2) { prop_assert_eq!(w[0].end_us(), w[1].start_us); }
            let media = &mine[0].media;
            prop_assert!(mine.iter().all(|c| &c.media == media));
            // Each showing its own media; the first showing of a slide uses it.
            prop_assert!(seen.insert(media.clone()), "media {} shown twice", media);
            if first_use.insert(s.media.clone()) {
                prop_assert_eq!(media, &s.media);
            } else {
                prop_assert_eq!(d.media(media).unwrap().instance_of.as_deref(), Some(d.media(&s.media).unwrap().root()));
            }
            // A video plays what is left of it, then holds.
            let m = d.media(media).unwrap();
            if m.kind == MediaKind::Video {
                let played = (s.to_us - s.from_us).min(m.duration_us - s.source_in_us);
                prop_assert_eq!(mine[0].source_in_us, s.source_in_us);
                prop_assert_eq!(mine[0].hold, played <= 0);
                prop_assert_eq!(mine.len(), if played > 0 && played < s.to_us - s.from_us { 2 } else { 1 });
            }
            owner.push(media.clone());
        }
        // Annotations keep their in and out (clamped to their showing).
        let live: Vec<_> = d.annotations.objects.iter().filter(|o| !plan.annotations.objects.iter().any(|p| p.id == o.id)).collect();
        for a in &take.annotations {
            let i = take.shown.iter().position(|s| s.media == a.media && s.from_us <= a.in_us && a.in_us < s.to_us).unwrap();
            let s = &take.shown[i];
            let span = vec![(a.in_us, a.out_us.min(s.to_us))];
            let hit = live.iter().any(|o| o.media.as_deref() == Some(owner[i].as_str()) && d.annotation_span(o.id) == span);
            prop_assert!(hit, "annotation {:?} lost its span {:?}", a.media, span);
        }
        // The voice: pass time T is file time T - offset.
        let vt = d.voice_track().unwrap();
        if offset.max(0) < voice_len + offset.min(0) || offset >= 0 {
            let c = &vt.clips[0];
            prop_assert_eq!(c.start_us, offset.max(0));
            prop_assert_eq!(c.source_at(c.start_us + 10) , c.start_us + 10 - offset);
        }
        // One undo step back to the plan.
        prop_assert!(h.undo());
        prop_assert!(!h.can_undo());
        prop_assert_eq!(&h.document().tracks, &plan.tracks);
        prop_assert_eq!(&h.document().annotations.objects, &plan.annotations.objects);
    }
}
