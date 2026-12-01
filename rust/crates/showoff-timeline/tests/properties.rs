//! Property tests over random edit sequences: no overlaps, linked clips
//! aligned, ripple closes exactly the gap, keyframes untouched, time maps
//! round-trip.

#![allow(clippy::unwrap_used)]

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
            prop_assert!(
                c.start_us >= 0 && c.len_us() >= 1 && c.source_in_us >= 0 && c.source_out_us <= LEN
            );
        }
    }
    Ok(())
}

/// Every link group: one clip per track, all with the same placement.
fn linked_aligned(d: &VideoDocument) -> Result<(), TestCaseError> {
    let mut groups: BTreeMap<u64, Vec<&Clip>> = BTreeMap::new();
    for c in d.tracks.iter().flat_map(|t| t.clips.iter()) {
        if let Some(l) = c.link {
            groups.entry(l).or_default().push(c);
        }
    }
    for (l, g) in groups {
        prop_assert_eq!(g.len(), d.tracks.len(), "group {} lost a member", l);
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
    fn edits_never_overlap_and_never_move_keys(ops in proptest::collection::vec((op(), any::<bool>()), 1..25)) {
        let mut d = doc();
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
    fn linked_edits_keep_tracks_aligned(ops in proptest::collection::vec(op(), 1..25)) {
        let mut d = doc();
        for op in &ops {
            let Some(c) = to_command(&d, op, true) else { continue };
            let _ = d.apply(&c);
            linked_aligned(&d)?;
        }
    }

    /// Ripple delete moves every later clip on the tracks it touches left by
    /// exactly the deleted length, and nothing else.
    #[test]
    fn ripple_delete_closes_exactly_the_gap(
        ops in proptest::collection::vec((op(), any::<bool>()), 0..12),
        pick in any::<usize>(),
        linked in any::<bool>(),
    ) {
        let mut d = doc();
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
        for (tb, ta) in before.tracks.iter().zip(&d.tracks) {
            let removed: Vec<&Clip> = tb.clips.iter().filter(|c| gone.contains(&c.id)).collect();
            for c in tb.clips.iter().filter(|c| !gone.contains(&c.id)) {
                let shift: i64 = removed.iter().filter(|r| c.start_us >= r.end_us()).map(|r| r.len_us()).sum();
                let after = ta.clips.iter().find(|x| x.id == c.id).unwrap();
                prop_assert_eq!(after.start_us, c.start_us - shift);
                prop_assert_eq!((after.source_in_us, after.source_out_us), (c.source_in_us, c.source_out_us));
            }
        }
    }

    /// Splitting keeps every source microsecond exactly once and never grows
    /// the timeline.
    #[test]
    fn split_keeps_the_source(ops in proptest::collection::vec((op(), any::<bool>()), 0..10), at in 0i64..LEN * 2) {
        let mut d = doc();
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
    fn time_maps_round_trip(ops in proptest::collection::vec((op(), any::<bool>()), 0..15), probes in proptest::collection::vec(0i64..LEN * 2, 20)) {
        let mut d = doc();
        for (op, l) in &ops {
            if let Some(c) = to_command(&d, op, *l) { let _ = d.apply(&c); }
        }
        for &t in &probes {
            if let Some(s) = d.timeline_to_source(t) {
                let back = d.source_to_timeline(s);
                // One source microsecond spans 1 / speed timeline microseconds.
                let speed = d.clips_at(t).into_iter().map(|(_, c)| c.speed).next().unwrap();
                let tol = (1.0 / speed).ceil() as i64;
                prop_assert!(back.iter().any(|&b| (b - t).abs() <= tol), "t {} -> s {} -> {:?}", t, s, back);
            }
            let s = t / 2;
            for b in d.source_to_timeline(s) {
                // Some clip under b plays s (within its speed).
                let ok = d.clips_at(b).iter().any(|(_, c)| {
                    c.media == d.primary && (c.source_at(b) - s).abs() <= c.speed.ceil() as i64
                });
                prop_assert!(ok, "s {} -> t {}", s, b);
            }
        }
        // Every timeline time inside a video clip maps to a source time
        // (with no video left, the audio clips carry the timing).
        let has_video = d.tracks.iter().any(|t| t.kind == TrackKind::Video && !t.clips.is_empty());
        for &t in &probes {
            if has_video {
                prop_assert_eq!(d.clip_at(t).is_some(), d.timeline_to_source(t).is_some());
            }
        }
    }

    /// Undo after any sequence returns to the start; redo to the end.
    #[test]
    fn undo_and_redo_restore_exactly(ops in proptest::collection::vec((op(), any::<bool>()), 1..15)) {
        let start = doc();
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
