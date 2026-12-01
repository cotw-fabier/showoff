//! Property tests over random edit sequences: no overlaps, linked clips
//! aligned, ripple closes exactly the gap, keyframes untouched, time maps
//! round-trip. Every M3 property runs on a one-recording document and on one
//! with several media (a recording, an image and a video slide with sound,
//! a voice take, annotations on three media), and on M5's sample show. M4
//! and M5 properties follow.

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

/// M5's sample show: slides, a clip scene with sound and holds, three live
/// angles, unlinked mic and system tracks, annotations on three media.
fn show_doc() -> VideoDocument {
    VideoDocument::from_json(include_str!("samples/show.json")).unwrap()
}

fn docs() -> impl Strategy<Value = VideoDocument> {
    prop_oneof![Just(doc()), Just(doc_many()), Just(show_doc())]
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
            prop_assert!(
                c.start_us >= 0 && c.len_us() >= 1 && (c.source_in_us >= 0 || c.hold) && end_ok
            );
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
                        // (A partner that did not move carries nothing: in a group
                        // pulled apart by unlinked edits, the moved one leads.)
                        before.linked(c.id).iter().find_map(|p| shift.get(p).copied().filter(|s| *s != 0)).unwrap_or(0)
                    } else {
                        0
                    };
                    m.insert(c.id, (c.start_us - s, c.source_in_us, c.source_out_us));
                }
            }
            m
        };
        // M5 sync lock: in a show, locked tracks the delete did not touch
        // follow the program's ripple (checked below); M3's rule holds for
        // every other track.
        let program_cut: Vec<(i64, i64)> = before
            .program()
            .map(|t| t.clips.iter().filter(|c| gone.contains(&c.id)).map(|c| (c.start_us, c.end_us())).collect())
            .unwrap_or_default();
        let locked: Vec<TrackId> = before
            .locked_tracks()
            .into_iter()
            .filter(|t| !rippled.contains(t) && !program_cut.is_empty())
            .collect();
        let on_locked = |id: &ClipId| before.tracks.iter().chain(&d.tracks).any(|t| locked.contains(&t.id) && t.clips.iter().any(|c| c.id == *id));
        let got: BTreeMap<ClipId, (i64, i64, i64)> = d
            .tracks
            .iter()
            .filter(|t| !locked.contains(&t.id))
            .flat_map(|t| t.clips.iter().map(|c| (c.id, (c.start_us, c.source_in_us, c.source_out_us))))
            .collect();
        let expect = |follow: bool| -> BTreeMap<ClipId, (i64, i64, i64)> {
            expect(follow).into_iter().filter(|(k, _)| !on_locked(k)).collect()
        };
        let diff = |e: &BTreeMap<ClipId, (i64, i64, i64)>| -> Vec<(ClipId, (i64, i64, i64), (i64, i64, i64))> {
            got.iter().filter(|(k, v)| e.get(k) != Some(v)).map(|(k, v)| (*k, *v, e.get(k).copied().unwrap_or_default())).collect()
        };
        prop_assert!(got == expect(linked) || got == expect(false), "ripple moved the wrong clips: deleted {:?}, {:?} / {:?}", gone, diff(&expect(linked)), diff(&expect(false)));
        locked_follow(&before, &d, &locked, &program_cut)?;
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

/// Sync lock: each locked track after the edit plays, at every timeline
/// time `t`, what it played before at the time `t` came from once the
/// program ranges `cut` (before the edit) were removed.
fn locked_follow(
    before: &VideoDocument,
    after: &VideoDocument,
    locked: &[TrackId],
    cut: &[(i64, i64)],
) -> Result<(), TestCaseError> {
    let mut cut = cut.to_vec();
    cut.sort_unstable();
    let back = |t: i64| {
        let mut t0 = t;
        for &(a, b) in &cut {
            if t0 >= a {
                t0 += b - a;
            }
        }
        t0
    };
    for &id in locked {
        let (tb, ta) = (before.track(id).unwrap(), after.track(id).unwrap());
        let end = tb.end_us().max(ta.end_us());
        for t in (0..end).step_by(97_003) {
            let was = sample(tb, back(t));
            let is = sample(ta, t);
            if let (Some(w), Some(i)) = (&was, &is) {
                prop_assert!(
                    w.0 == i.0 && (w.1 - i.1).abs() <= 1,
                    "track {} at {}: {:?} was {:?}",
                    id,
                    t,
                    is,
                    was
                );
            } else if was.is_some() != is.is_some() {
                // Only rounding at a piece's edge may differ.
                let near = |tr: &Track, x: i64| {
                    tr.clips
                        .iter()
                        .any(|c| (c.start_us - x).abs() <= 2 || (c.end_us() - x).abs() <= 2)
                };
                prop_assert!(
                    near(ta, t) || near(tb, back(t)),
                    "track {} at {}: {:?} was {:?}",
                    id,
                    t,
                    is,
                    was
                );
            }
        }
    }
    Ok(())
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

// ---------------------------------------------------------------- M5

const SCENES: [&str; 6] = ["s-a", "s-b", "c", "d", "w", "r"];

/// A plan of two slides, a clip scene (3 s with sound, in 0.5 s, out
/// 2.5 s), a display, a window and a region.
fn show_plan() -> ShowPlan {
    let mut plan = ShowPlan::new("P", (1920, 1080), vec![]);
    let scene = |id: &str, key: u8, source: SceneSource| Scene {
        id: id.into(),
        label: id.into(),
        key: Some(key),
        notes: None,
        fill: key.is_multiple_of(2),
        source,
    };
    plan.scenes = vec![
        scene(
            "s-a",
            1,
            SceneSource::Slide {
                media: Media::image("ma", "media/a.png", 1920, 1080),
            },
        ),
        scene(
            "s-b",
            2,
            SceneSource::Slide {
                media: Media::image("mb", "media/b.png", 800, 600),
            },
        ),
        scene(
            "c",
            3,
            SceneSource::Clip {
                media: Media::video("mc", "media/c.mp4", 3_000_000, 1280, 720, &[2]),
                in_us: Some(500_000),
                out_us: Some(2_500_000),
            },
        ),
        scene("d", 4, SceneSource::Display { display: 1 }),
        scene(
            "w",
            5,
            SceneSource::Window {
                window: 7,
                app_bundle_id: None,
                app_name: None,
                title: None,
            },
        ),
        scene(
            "r",
            6,
            SceneSource::Region {
                display: 1,
                rect: Rect::new(0.0, 0.0, 640.0, 360.0),
            },
        ),
    ];
    plan.check().unwrap();
    plan
}

/// A random take: (duration, per source (offset, shortfall), switches as
/// (gap, scene index), annotations as (scene index, visit, in fraction,
/// length fraction)).
fn take_parts() -> impl Strategy<
    Value = (
        i64,
        Vec<(i64, i64)>,
        Vec<(i64, usize)>,
        Vec<(usize, u32, f64, f64)>,
    ),
> {
    (
        1_000i64..30_000_000,
        proptest::collection::vec(
            (
                0i64..40_000,
                prop_oneof![3 => Just(0i64), 1 => 0i64..5_000_000],
            ),
            3,
        ),
        proptest::collection::vec(
            (
                prop_oneof![3 => 0i64..4_000_000, 1 => 0i64..2_000],
                0usize..6,
            ),
            1..14,
        ),
        proptest::collection::vec((0usize..3, 0u32..3, 0.0f64..1.0, 0.0f64..0.5), 0..6),
    )
}

fn make_take(
    duration: i64,
    sources: &[(i64, i64)],
    switches: &[(i64, usize)],
    annots: &[(usize, u32, f64, f64)],
) -> ShowTake {
    let plan = show_plan();
    let mut t = 0;
    let switches: Vec<Switch> = switches
        .iter()
        .map(|&(gap, i)| {
            t += gap;
            Switch {
                at_us: t,
                scene: SCENES[i].into(),
            }
        })
        .collect();
    let object = showoff_timeline::annot::Object::new(
        ObjectId(1),
        serde_json::from_str(r#"{"kind":"step","center":{"x":5,"y":5}}"#).unwrap(),
    );
    ShowTake {
        duration_us: duration,
        sources: ["d", "w", "r"]
            .iter()
            .zip(sources)
            .enumerate()
            .map(|(i, (scene, &(off, short)))| {
                let mut m = Media::recording(
                    "x",
                    (duration - off - short).max(1),
                    1920,
                    1080,
                    i == 0,
                    i == 0,
                );
                m.id = format!("src-{i}");
                m.path = format!("sources/{i}/recording.mp4");
                m.show_offset_us = Some(off);
                TakeSource {
                    angle: format!("a{i}"),
                    scenes: vec![scene.to_string()],
                    media: m,
                }
            })
            .collect(),
        audio_from: Some("src-0".into()),
        voice: None,
        switches,
        pauses_removed: true,
        annotations: annots
            .iter()
            .map(|&(i, at_visit, a, b)| {
                let in_us = (duration as f64 * a) as i64;
                ShowAnnotation {
                    scene: SCENES[i].into(),
                    source: None,
                    at_visit,
                    object: object.clone(),
                    in_us,
                    out_us: in_us + 1 + (duration as f64 * b) as i64,
                }
            })
            .collect(),
        markers: vec![],
        plan,
    }
}

/// The visits a take should produce (a model of the rules, written apart
/// from the builder): (scene, start, end).
fn model_visits(take: &ShowTake) -> Vec<(String, i64, i64)> {
    let mut raw: Vec<(String, i64, i64)> = vec![];
    for s in &take.switches {
        if raw.last().is_some_and(|v| v.0 == s.scene) {
            continue;
        }
        let at = s.at_us.clamp(0, take.duration_us);
        if let Some(l) = raw.last_mut() {
            l.2 = at;
        }
        raw.push((s.scene.clone(), at, take.duration_us));
    }
    raw[0].1 = 0;
    let mut out: Vec<(String, i64, i64)> = vec![];
    let mut carry = None;
    for mut v in raw {
        if v.2 - v.1 < MIN_CLIP_US {
            match out.last_mut() {
                Some(l) => l.2 = v.2,
                None => carry = carry.or(Some(v.1)),
            }
            continue;
        }
        if let Some(c) = carry.take() {
            v.1 = c;
        }
        match out.last_mut() {
            Some(l) if l.0 == v.0 => l.2 = v.2,
            _ => out.push(v),
        }
    }
    out
}

/// The program covers `[0, len)` end to end.
fn covers(d: &VideoDocument, len: i64) -> Result<(), TestCaseError> {
    let clips = &d.program().unwrap().clips;
    prop_assert_eq!(clips.first().map(|c| c.start_us), Some(0));
    for w in clips.windows(2) {
        prop_assert_eq!(w[0].end_us(), w[1].start_us, "gap or overlap {:?}", w);
    }
    prop_assert_eq!(clips.last().unwrap().end_us(), len);
    Ok(())
}

/// Every live clip of the program plays its source at show time (`show`
/// maps timeline to show time) within `tol` (holds aside: before a
/// source's first frame and after its end).
fn live_in_sync(
    d: &VideoDocument,
    show: &dyn Fn(i64) -> i64,
    tol: i64,
) -> Result<(), TestCaseError> {
    for c in &d.program().unwrap().clips {
        let m = d.media(&c.media).unwrap();
        if m.angle.is_none() || c.hold || c.speed != 1.0 {
            continue;
        }
        for t in [c.start_us, (c.start_us + c.end_us()) / 2, c.end_us() - 1] {
            let want = show(t) - m.show_offset();
            prop_assert!(
                (c.source_at(t) - want).abs() <= tol,
                "clip {} at {}: {} for {}",
                c.id,
                t,
                c.source_at(t),
                want
            );
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
enum AngleOp {
    Switch { pick: usize, to: usize },
    Cut { at: i64, to: usize },
    Roll { pick: usize, by: i64 },
    Speed { pick: usize, speed: f64 },
}

fn angle_op() -> impl Strategy<Value = AngleOp> {
    prop_oneof![
        3 => (any::<usize>(), 0usize..9).prop_map(|(pick, to)| AngleOp::Switch { pick, to }),
        3 => (0i64..30_000_000, 0usize..9).prop_map(|(at, to)| AngleOp::Cut { at, to }),
        3 => (any::<usize>(), -6_000_000i64..6_000_000).prop_map(|(pick, by)| AngleOp::Roll { pick, by }),
        1 => (any::<usize>(), prop_oneof![Just(0.25), Just(0.5), Just(2.0), Just(3.0), 0.25f64..4.0])
            .prop_map(|(pick, speed)| AngleOp::Speed { pick, speed }),
    ]
}

/// Targets: the six scenes, then the three angles.
fn angle_ref(i: usize) -> AngleRef {
    if i < 6 {
        AngleRef::Scene {
            scene: SCENES[i].into(),
        }
    } else {
        AngleRef::Angle {
            angle: format!("a{}", i - 6),
        }
    }
}

fn angle_command(d: &VideoDocument, op: &AngleOp) -> VideoCommand {
    let clips = &d.program().unwrap().clips;
    let pick = |i: usize| &clips[i % clips.len()];
    match *op {
        AngleOp::Switch { pick: p, to } => VideoCommand::SwitchAngle {
            clip: pick(p).id,
            to: angle_ref(to),
        },
        AngleOp::Cut { at, to } => VideoCommand::Cut {
            at_us: at % d.duration_us().max(1),
            to: angle_ref(to),
        },
        AngleOp::Roll { pick: p, by } => {
            let c = pick(p);
            VideoCommand::Roll {
                clip: c.id,
                edge_us: c.end_us() + by,
            }
        }
        AngleOp::Speed { pick: p, speed } => VideoCommand::Speed {
            clips: vec![pick(p).id],
            speed,
            ripple: true,
            linked: true,
        },
    }
}

fn program_spans(d: &VideoDocument) -> Vec<(ClipId, i64, i64)> {
    d.program()
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.id, c.start_us, c.end_us()))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1000, ..ProptestConfig::default() })]

    /// The take builder: the program covers the show end to end; every kept
    /// switch is a cut at its time and each visit shows its scene; live
    /// clips are in sync with show time; each slide or clip visit has its
    /// own media (revisits are instances of the scene's media); clip visits
    /// start at their in point; annotations land on a visit of their scene
    /// inside it; mic and system span the show unlinked; one undo step.
    #[test]
    fn take_builder_coverage_and_sync((duration, sources, switches, annots) in take_parts()) {
        let take = make_take(duration, &sources, &switches, &annots);
        let shown: std::collections::HashSet<String> = model_visits(&take).into_iter().map(|v| v.0).collect();
        let annotations_ok = take.annotations.iter().all(|a| shown.contains(&a.scene));
        let built = VideoDocument::new_show(&take, CursorSettings::default());
        if !annotations_ok {
            prop_assert!(built.is_err());
            return Ok(());
        }
        let d = built.unwrap();
        d.check().map_err(TestCaseError::fail)?;
        covers(&d, duration)?;
        let visits = model_visits(&take);
        let clips = &d.program().unwrap().clips;
        let mut media_seen = std::collections::HashSet::new();
        for (scene, a, b) in &visits {
            let mine: Vec<&Clip> = clips.iter().filter(|c| c.start_us >= *a && c.start_us < *b).collect();
            prop_assert!(!mine.is_empty());
            prop_assert_eq!(mine[0].start_us, *a, "no cut at {}", a);
            prop_assert_eq!(mine.last().unwrap().end_us(), *b);
            prop_assert!(mine.iter().all(|c| c.scene.as_deref() == Some(scene.as_str())));
            let info = d.scene_info(scene).unwrap();
            let m = d.media(&mine[0].media).unwrap();
            if info.kind.is_live() {
                prop_assert_eq!(Some(&mine[0].media), info.media.as_ref());
            } else {
                prop_assert!(media_seen.insert(mine[0].media.clone()), "media {} reused", mine[0].media);
                prop_assert_eq!(m.root(), info.media.as_deref().unwrap());
                if info.kind == SceneKind::Clip {
                    prop_assert_eq!(mine[0].source_in_us, 500_000);
                    prop_assert_eq!(m.show_offset() + 500_000, *a);
                    let plays = (b - a).min(2_000_000);
                    prop_assert_eq!(mine[0].len_us(), plays);
                    prop_assert_eq!(mine.len(), if b - a > 2_000_000 { 2 } else { 1 });
                } else {
                    prop_assert_eq!(mine[0].source_in_us, *a);
                }
            }
        }
        for t in [0, duration / 3, duration / 2, duration - 1] {
            prop_assert_eq!(d.show_time_at(t).map(|s| (s - t).abs() <= 40_000), Some(true));
        }
        live_in_sync(&d, &|t| t, 0)?;
        for o in &d.annotations.objects {
            let media = o.media.as_deref().unwrap();
            let span = d.annotation_span(o.id);
            prop_assert_eq!(span.len(), 1, "annotation on {} shows {:?}", media, span);
            let (s, e) = span[0];
            prop_assert!(visits.iter().any(|(_, a, b)| *a <= s && e <= *b));
        }
        for t in d.tracks.iter().filter(|t| t.role.is_some()) {
            prop_assert!(t.clips.len() <= 1);
            for c in &t.clips {
                prop_assert_eq!(c.link, None);
                prop_assert_eq!(c.start_us, sources[0].0);
            }
        }
        // As a re-take on a show: one undo step.
        let mut h = History::new(show_doc());
        h.apply(&VideoCommand::ShowTake { take: Box::new(take) }).unwrap();
        covers(h.document(), duration)?;
        prop_assert_eq!(h.undo_len(), 1);
        prop_assert!(h.undo());
        prop_assert_eq!(&h.document().tracks, &show_doc().tracks);
    }

    /// Angle edits on a built take: the program stays whole and as long as
    /// before; `switch_angle` keeps the clip's span and changes nothing
    /// outside it; `roll` never changes the program's length or any clip but
    /// the two at the cut (and their partners); `cut` then undo is the
    /// identity; live clips stay in sync with show time throughout.
    #[test]
    fn angle_edits_keep_the_program_whole(
        (duration, sources, switches) in take_parts().prop_map(|(d, s, w, _)| (d, s, w)),
        ops in proptest::collection::vec(angle_op(), 1..20),
    ) {
        let take = make_take(duration, &sources, &switches, &[]);
        let start = VideoDocument::new_show(&take, CursorSettings::default()).unwrap();
        let mut h = History::new(start.clone());
        let mut len = duration;
        let mut synced = true;
        for op in &ops {
            let d = h.document().clone();
            let c = angle_command(&d, op);
            let res = h.apply(&c);
            let after = h.document().clone();
            after.check().map_err(TestCaseError::fail)?;
            if matches!(c, VideoCommand::Speed { .. }) && res.is_ok() {
                // A rippled speed change keeps the program whole; show time
                // and timeline time part from here on.
                len = after.program().unwrap().end_us();
                synced = false;
            }
            covers(&after, len)?;
            if synced {
                live_in_sync(&after, &|t| t, 0)?;
            }
            prop_assert_eq!(&after.annotations, &d.annotations);
            if res.is_err() {
                prop_assert_eq!(&after, &d);
                continue;
            }
            match (&c, op) {
                (VideoCommand::SwitchAngle { clip, .. }, _) => {
                    let (_, old) = d.clip(*clip).unwrap();
                    let span = (old.start_us, old.end_us());
                    let outside = |x: &VideoDocument| -> Vec<(ClipId, i64, i64)> {
                        program_spans(x).into_iter().filter(|&(_, a, _)| a < span.0 || a >= span.1).collect()
                    };
                    prop_assert_eq!(outside(&after), outside(&d));
                    let inside: Vec<(ClipId, i64, i64)> = program_spans(&after).into_iter().filter(|&(_, a, _)| a >= span.0 && a < span.1).collect();
                    prop_assert_eq!(inside.first().map(|x| x.1), Some(span.0));
                    prop_assert_eq!(inside.last().map(|x| x.2), Some(span.1));
                    prop_assert_eq!(after.clip(*clip).map(|(_, c)| c.start_us), Some(span.0));
                }
                (VideoCommand::Roll { clip, .. }, _) => {
                    let before = program_spans(&d);
                    let now = program_spans(&after);
                    prop_assert_eq!(before.len(), now.len());
                    prop_assert_eq!(before.last().map(|x| x.2), now.last().map(|x| x.2));
                    let i = before.iter().position(|x| x.0 == *clip).unwrap();
                    for (k, (b, n)) in before.iter().zip(&now).enumerate() {
                        if k != i && k != i + 1 {
                            prop_assert_eq!(b, n);
                        }
                    }
                    if before != now {
                        prop_assert_eq!(now[i].2, now[i + 1].1);
                        prop_assert_eq!(now[i].1, before[i].1);
                        prop_assert_eq!(now[i + 1].2, before[i + 1].2);
                    }
                }
                (VideoCommand::Cut { .. }, _) => {
                    // Cut then undo is the identity.
                    let mut probe = History::new(d.clone());
                    probe.apply(&c).unwrap();
                    prop_assert!(probe.undo() || probe.document() == &d);
                    let mut back = d.clone();
                    back.next_id = probe.document().next_id;
                    back.annotations.next_id = probe.document().annotations.next_id;
                    prop_assert_eq!(probe.document(), &back);
                }
                _ => {}
            }
        }
        // Everything undoes back to the take.
        while h.undo() {}
        let mut s = start.clone();
        s.next_id = h.document().next_id;
        s.annotations.next_id = h.document().annotations.next_id;
        prop_assert_eq!(h.document(), &s);
    }
}

#[derive(Debug, Clone)]
enum RippleOp {
    Trim { pick: usize, out: bool, by: i64 },
    Delete { pick: usize, linked: bool },
    Speed { pick: usize, speed: f64 },
    Duration { pick: usize, us: i64 },
    Remove { pick: usize },
    Lift { pick: usize },
    Angle(AngleOp),
}

fn ripple_op() -> impl Strategy<Value = RippleOp> {
    prop_oneof![
        3 => (any::<usize>(), any::<bool>(), -3_000_000i64..3_000_000)
            .prop_map(|(pick, out, by)| RippleOp::Trim { pick, out, by }),
        2 => (any::<usize>(), any::<bool>()).prop_map(|(pick, linked)| RippleOp::Delete { pick, linked }),
        2 => (any::<usize>(), prop_oneof![Just(0.5), Just(2.0), 0.25f64..4.0])
            .prop_map(|(pick, speed)| RippleOp::Speed { pick, speed }),
        1 => (any::<usize>(), 1_000i64..5_000_000).prop_map(|(pick, us)| RippleOp::Duration { pick, us }),
        1 => any::<usize>().prop_map(|pick| RippleOp::Remove { pick }),
        1 => any::<usize>().prop_map(|pick| RippleOp::Lift { pick }),
        2 => angle_op().prop_map(RippleOp::Angle),
    ]
}

fn ripple_command(d: &VideoDocument, op: &RippleOp) -> Option<VideoCommand> {
    let clips = &d.program()?.clips;
    let pick = |i: usize| clips.get(i % clips.len().max(1));
    Some(match *op {
        RippleOp::Trim { pick: p, out, by } => {
            let c = pick(p)?;
            VideoCommand::Trim {
                clip: c.id,
                edge: if out { Edge::Out } else { Edge::In },
                to_us: if out {
                    c.end_us() + by
                } else {
                    c.start_us + by
                },
                ripple: true,
                linked: true,
            }
        }
        RippleOp::Delete { pick: p, linked } => VideoCommand::Delete {
            clips: vec![pick(p)?.id],
            ripple: true,
            linked,
        },
        RippleOp::Speed { pick: p, speed } => VideoCommand::Speed {
            clips: vec![pick(p)?.id],
            speed,
            ripple: true,
            linked: true,
        },
        RippleOp::Duration { pick: p, us } => VideoCommand::SlideDuration {
            clip: pick(p)?.id,
            duration_us: us,
        },
        RippleOp::Remove { pick: p } => VideoCommand::RemoveSlide { clip: pick(p)?.id },
        RippleOp::Lift { pick: p } => VideoCommand::Delete {
            clips: vec![pick(p)?.id],
            ripple: false,
            linked: true,
        },
        RippleOp::Angle(ref a) => angle_command(d, a),
    })
}

/// Every piece of locked audio plays the show time of the live picture
/// above it (live angles at speed 1, holds aside), within `tol`.
fn audio_in_sync(d: &VideoDocument, tol: i64) -> Result<(), TestCaseError> {
    let program = d.program().unwrap();
    for id in d.locked_tracks() {
        for a in &d.track(id).unwrap().clips {
            let am = d.media(&a.media).unwrap();
            for t in [a.start_us, (a.start_us + a.end_us()) / 2, a.end_us() - 1] {
                let Some(v) = program.clip_at(t) else {
                    continue;
                };
                let vm = d.media(&v.media).unwrap();
                if vm.angle.is_none() || v.hold || v.speed != 1.0 || a.speed != 1.0 {
                    continue;
                }
                let audio = a.source_at(t) + am.show_offset();
                let video = d.clip_show_time(v, t);
                prop_assert!(
                    (audio - video).abs() <= tol,
                    "audio clip {} under clip {} at {}: {} vs {}",
                    a.id,
                    v.id,
                    t,
                    audio,
                    video
                );
            }
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1000, ..ProptestConfig::default() })]

    /// Sync lock: after any sequence of rippling program edits (trim,
    /// delete, speed, slide duration, remove), every surviving piece of mic
    /// and system audio sits at the show time of the live picture above it;
    /// lifts and angle edits leave the locked tracks untouched.
    #[test]
    fn locked_audio_stays_in_sync(
        (duration, sources, switches) in take_parts().prop_map(|(d, s, w, _)| (d, s, w)),
        ops in proptest::collection::vec(ripple_op(), 1..20),
    ) {
        let take = make_take(duration, &sources, &switches, &[]);
        let mut d = VideoDocument::new_show(&take, CursorSettings::default()).unwrap();
        audio_in_sync(&d, 0)?;
        // Under a clip at another speed the audio is not stretched, so the
        // picture there runs at its own pace by design; an angle edit made
        // inside it would inherit that, so angle edits stop once one exists.
        let mut slowed = false;
        // A roll after a ripple edit can meet two stretches of show time
        // that the edit joined: the extended clip shows its own, the audio
        // under it the other's (rolls never touch audio). So rolls only run
        // before the first ripple edit.
        let mut rippled = false;
        for op in &ops {
            if slowed && matches!(op, RippleOp::Angle(_)) {
                continue;
            }
            if rippled && matches!(op, RippleOp::Angle(AngleOp::Roll { .. })) {
                continue;
            }
            let Some(c) = ripple_command(&d, op) else { break };
            let before = d.clone();
            let lift = matches!(
                op,
                RippleOp::Lift { .. }
                    | RippleOp::Angle(AngleOp::Switch { .. } | AngleOp::Cut { .. } | AngleOp::Roll { .. })
            );
            if d.apply(&c).is_err() {
                prop_assert_eq!(&d, &before);
                continue;
            }
            d.check().map_err(TestCaseError::fail)?;
            no_overlaps(&d)?;
            slowed |= d.program().unwrap().clips.iter().any(|v| v.speed != 1.0);
            rippled |= !lift && d.program() != before.program();
            if lift {
                for id in d.locked_tracks() {
                    prop_assert_eq!(&d.track(id).unwrap().clips, &before.track(id).unwrap().clips, "{:?} moved locked audio", c);
                }
            }
            audio_in_sync(&d, 0)?;
            if d.program().is_none_or(|t| t.clips.is_empty()) {
                break;
            }
        }
    }
}
