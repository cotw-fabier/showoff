//! The SOIT format: round trip, truncation at every byte offset, repair,
//! garbage, and the JSON Lines dump.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use proptest::prelude::*;
use showoff_input::{
    CaptureFrame, DumpOptions, Event, HEADER_LEN, Header, InputError, Mark, Record, Writer,
    dump_jsonl, kind, parse, read, repair, valid_len,
};

fn header() -> Header {
    Header::new(1_000_000, (125, 3), 1_764_000_000_000)
}

/// The file bytes for `records`, and the end offset of each record.
fn encode(records: &[Record]) -> (Vec<u8>, Vec<usize>) {
    let mut writer = Writer::new(Vec::new(), &header()).unwrap();
    let mut ends = Vec::new();
    for record in records {
        writer.write(record).unwrap();
        writer.flush().unwrap();
        ends.push(writer.get_ref().len());
    }
    writer.flush().unwrap();
    (writer.get_ref().clone(), ends)
}

fn coord() -> impl Strategy<Value = f32> {
    -10_000.0f32..10_000.0
}

fn mark() -> impl Strategy<Value = Mark> {
    prop_oneof![
        Just(Mark::Pause),
        Just(Mark::Resume),
        Just(Mark::Marker(None)),
        "[a-z ]{1,20}".prop_map(|s| Mark::Marker(Some(s))),
        "[a-z]{1,12}"
            .prop_filter("not a known mark", |s| {
                !matches!(s.as_str(), "pause" | "resume" | "marker")
            })
            .prop_map(Mark::Other),
    ]
}

fn event() -> impl Strategy<Value = Event> {
    prop_oneof![
        (coord(), coord()).prop_map(|(x, y)| Event::Move { x, y }),
        (0u8..5, any::<bool>(), 0u8..4, coord(), coord()).prop_map(
            |(button, down, clicks, x, y)| Event::Button {
                button,
                down,
                clicks,
                x,
                y
            }
        ),
        (coord(), coord(), any::<bool>(), coord(), coord()).prop_map(
            |(dx, dy, continuous, x, y)| Event::Scroll {
                dx,
                dy,
                continuous,
                x,
                y
            }
        ),
        (any::<u16>(), any::<bool>(), any::<bool>(), any::<u32>()).prop_map(
            |(keycode, down, repeat, flags)| Event::Key {
                keycode,
                down,
                repeat,
                flags
            }
        ),
        any::<u32>().prop_map(|flags| Event::Flags { flags }),
        any::<u64>().prop_map(|id| Event::Cursor { id }),
        (
            any::<u64>(),
            0.0f32..64.0,
            0.0f32..64.0,
            proptest::collection::vec(any::<u8>(), 0..300)
        )
            .prop_map(|(id, hot, size, png)| Event::CursorDef {
                id,
                hot_x: hot,
                hot_y: hot / 2.0,
                width_pt: size,
                height_pt: size,
                png,
            }),
        any::<u64>().prop_map(|first_pts_host_ns| Event::VideoStart { first_pts_host_ns }),
        mark().prop_map(Event::Mark),
        (
            -5000.0f64..5000.0,
            -5000.0f64..5000.0,
            1.0f64..8000.0,
            0.5f64..4.0
        )
            .prop_map(|(x, y, w, scale)| Event::CaptureFrame(CaptureFrame {
                x,
                y,
                w,
                h: w / 2.0,
                scale
            })),
        (11u8..=255, proptest::collection::vec(any::<u8>(), 0..40))
            .prop_map(|(kind, payload)| Event::Unknown { kind, payload }),
    ]
}

fn records() -> impl Strategy<Value = Vec<Record>> {
    proptest::collection::vec(
        (any::<u64>(), event()).prop_map(|(t, e)| Record::new(t, e)),
        0..24,
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    #[test]
    fn records_round_trip(records in records()) {
        let (bytes, _) = encode(&records);
        let track = parse(&bytes).unwrap();
        prop_assert_eq!(track.header, header());
        prop_assert_eq!(&track.records, &records);
        prop_assert_eq!(track.trailing_bytes, 0);
        prop_assert_eq!(track.valid_len, bytes.len() as u64);
    }

    /// Cut the file at every byte offset: the reader returns exactly the
    /// records that ended before the cut, and repair's length is where the
    /// last of them ends.
    #[test]
    fn truncation_at_every_offset_keeps_every_whole_record(records in records()) {
        let (bytes, ends) = encode(&records);
        for cut in 0..=bytes.len() {
            let prefix = &bytes[..cut];
            if cut < usize::from(HEADER_LEN) {
                prop_assert!(parse(prefix).is_err());
                prop_assert!(valid_len(prefix).is_err());
                continue;
            }
            let whole = ends.iter().filter(|&&end| end <= cut).count();
            let end = if whole == 0 { usize::from(HEADER_LEN) } else { ends[whole - 1] };
            let track = parse(prefix).unwrap();
            prop_assert_eq!(&track.records[..], &records[..whole]);
            prop_assert_eq!(track.valid_len, end as u64);
            prop_assert_eq!(track.trailing_bytes, (cut - end) as u64);
            prop_assert_eq!(valid_len(prefix).unwrap(), end as u64);
        }
    }

    /// Whatever follows a good prefix, the reader never panics and never
    /// loses the prefix.
    #[test]
    fn garbage_after_good_records_is_ignored(
        records in records(),
        garbage in proptest::collection::vec(any::<u8>(), 0..200),
    ) {
        let (mut bytes, _) = encode(&records);
        bytes.extend_from_slice(&garbage);
        let track = parse(&bytes).unwrap();
        prop_assert!(track.records.len() >= records.len());
        prop_assert_eq!(&track.records[..records.len()], &records[..]);
        prop_assert_eq!(track.valid_len + track.trailing_bytes, bytes.len() as u64);
    }

    #[test]
    fn any_bytes_after_a_header_never_panic(tail in proptest::collection::vec(any::<u8>(), 0..400)) {
        let mut bytes = header().encode().to_vec();
        bytes.extend_from_slice(&tail);
        let track = parse(&bytes).unwrap();
        prop_assert!(track.valid_len <= bytes.len() as u64);
    }

    /// Repair on disk at random cut points: the file ends up exactly as long
    /// as the good data, reads back the same records, and a second repair
    /// cuts nothing.
    #[test]
    fn repair_truncates_to_the_last_whole_record(records in records(), cut_frac in 0.0f64..=1.0) {
        let (bytes, _) = encode(&records);
        let cut = usize::from(HEADER_LEN) + ((bytes.len() - usize::from(HEADER_LEN)) as f64 * cut_frac) as usize;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.soit");
        std::fs::write(&path, &bytes[..cut]).unwrap();
        let before = parse(&bytes[..cut]).unwrap();
        let removed = repair(&path).unwrap();
        prop_assert_eq!(removed, before.trailing_bytes);
        let after = read(&path).unwrap();
        prop_assert_eq!(std::fs::metadata(&path).unwrap().len(), before.valid_len);
        prop_assert_eq!(after.records, before.records);
        prop_assert_eq!(after.trailing_bytes, 0);
        prop_assert_eq!(repair(&path).unwrap(), 0);
    }
}

#[test]
fn a_file_that_is_not_a_track_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.soit");
    let junk = b"not an input track at all, really not";
    std::fs::write(&path, junk).unwrap();
    assert!(matches!(read(&path), Err(InputError::NotATrack(_))));
    assert!(matches!(repair(&path), Err(InputError::NotATrack(_))));
    assert_eq!(std::fs::metadata(&path).unwrap().len(), junk.len() as u64);
    assert!(matches!(
        read(dir.path().join("missing")),
        Err(InputError::Io { .. })
    ));
}

#[test]
fn a_newer_version_is_refused() {
    let mut bytes = header().encode();
    bytes[4..6].copy_from_slice(&2u16.to_le_bytes());
    assert!(matches!(
        parse(&bytes),
        Err(InputError::UnsupportedVersion(2))
    ));
}

#[test]
fn a_longer_header_and_longer_payloads_are_read_for_forward_compatibility() {
    // A header with 8 extra bytes, then a move with 4 extra payload bytes.
    let mut bytes = header().encode().to_vec();
    bytes[6..8].copy_from_slice(&40u16.to_le_bytes());
    bytes.extend_from_slice(&[0xAB; 8]);
    let mut body = vec![kind::MOVE];
    body.extend_from_slice(&7u64.to_le_bytes());
    body.extend_from_slice(&1.5f32.to_le_bytes());
    body.extend_from_slice(&2.5f32.to_le_bytes());
    body.extend_from_slice(&[9, 9, 9, 9]);
    bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&body);
    let track = parse(&bytes).unwrap();
    assert_eq!(track.header.header_len, 40);
    assert_eq!(
        track.records,
        vec![Record::new(7, Event::Move { x: 1.5, y: 2.5 })]
    );
}

#[test]
fn a_whole_but_malformed_record_ends_the_good_data() {
    let good = Record::new(5, Event::Cursor { id: 3 });
    let (mut bytes, _) = encode(std::slice::from_ref(&good));
    let good_end = bytes.len();
    // A move record whose payload is too short for two floats.
    let mut body = vec![kind::MOVE];
    body.extend_from_slice(&6u64.to_le_bytes());
    body.extend_from_slice(&[1, 2, 3]);
    bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&body);
    let track = parse(&bytes).unwrap();
    assert_eq!(track.records, vec![good]);
    assert_eq!(track.valid_len, good_end as u64);
}

#[test]
fn marks_keep_labels_and_cut_long_ones_at_a_character_boundary() {
    assert_eq!(
        Mark::from_text(&Mark::Marker(Some("intro".into())).text()),
        Mark::Marker(Some("intro".into()))
    );
    let long = "é".repeat(200); // 400 bytes
    let text = Mark::Marker(Some(long)).text();
    assert!(text.len() <= 255);
    assert!(text.starts_with("marker:é"));
    let (bytes, _) = encode(&[Record::new(
        1,
        Event::Mark(Mark::Marker(Some("é".repeat(200)))),
    )]);
    let track = parse(&bytes).unwrap();
    assert_eq!(track.records[0].event, Event::Mark(Mark::from_text(&text)));
}

#[test]
fn video_time_subtracts_pauses() {
    let ms = 1_000_000u64;
    let records = vec![
        Record::new(
            100 * ms,
            Event::VideoStart {
                first_pts_host_ns: 100 * ms,
            },
        ),
        Record::new(200 * ms, Event::Mark(Mark::Pause)),
        Record::new(500 * ms, Event::Mark(Mark::Resume)),
        Record::new(700 * ms, Event::Mark(Mark::Pause)),
    ];
    let (bytes, _) = encode(&records);
    let track = parse(&bytes).unwrap();
    assert_eq!(track.video_start(), Some(100 * ms));
    assert_eq!(
        track.pauses(),
        vec![(200 * ms, Some(500 * ms)), (700 * ms, None)]
    );
    let v = |t: u64| track.video_time_ns(t * ms).map(|n| n / ms as i64);
    assert_eq!(v(150), Some(50));
    assert_eq!(v(300), Some(100)); // inside the first pause: its start
    assert_eq!(v(600), Some(200)); // 500 elapsed minus 300 paused
    assert_eq!(v(900), Some(300)); // inside the open pause
    assert_eq!(v(50), Some(-50));
}

#[test]
fn the_dump_is_json_lines_and_hides_keycodes_by_default() {
    let records = vec![
        Record::new(1_000_000, Event::Move { x: 1.25, y: 2.0 }),
        Record::new(
            2_000_000,
            Event::Key {
                keycode: 0x50,
                down: true,
                repeat: false,
                flags: 0,
            },
        ),
        Record::new(
            3_000_000,
            Event::Mark(Mark::Marker(Some("a \"quoted\"\nlabel".into()))),
        ),
        Record::new(
            4_000_000,
            Event::CursorDef {
                id: 0xAB,
                hot_x: 1.0,
                hot_y: 2.0,
                width_pt: 16.0,
                height_pt: 16.0,
                png: vec![1, 2, 3],
            },
        ),
    ];
    let (mut bytes, _) = encode(&records);
    bytes.extend_from_slice(&[1, 2, 3]); // a cut-off tail
    let track = parse(&bytes).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut out = Vec::new();
    dump_jsonl(
        &track,
        &mut out,
        &DumpOptions {
            keycodes: false,
            cursor_png_dir: Some(dir.path().to_owned()),
        },
    )
    .unwrap();
    let lines: Vec<serde_json::Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[0]["soit"], 1);
    assert_eq!(lines[1]["k"], "move");
    assert_eq!(lines[1]["x"], 1.25);
    assert_eq!(lines[1]["ms"], 0.0);
    assert_eq!(lines[2]["k"], "key");
    assert!(lines[2]["keycode"].is_null());
    assert_eq!(lines[3]["text"], "marker:a \"quoted\"\nlabel");
    assert_eq!(lines[4]["png_bytes"], 3);
    assert_eq!(
        std::fs::read(dir.path().join("cursor_00000000000000ab.png")).unwrap(),
        vec![1, 2, 3]
    );
    assert_eq!(lines[5]["k"], "end");
    assert_eq!(lines[5]["trailing_bytes"], 3);

    let mut out = Vec::new();
    dump_jsonl(
        &track,
        &mut out,
        &DumpOptions {
            keycodes: true,
            cursor_png_dir: None,
        },
    )
    .unwrap();
    let line: serde_json::Value =
        serde_json::from_str(String::from_utf8(out).unwrap().lines().nth(2).unwrap()).unwrap();
    assert_eq!(line["keycode"], 0x50);
}

fn frame(x: f64) -> CaptureFrame {
    CaptureFrame {
        x,
        y: 25.0,
        w: 1512.0,
        h: 982.0,
        scale: 2.0,
    }
}

#[test]
fn capture_frames_round_trip_and_sort_by_time() {
    let records = vec![
        Record::new(
            10,
            Event::VideoStart {
                first_pts_host_ns: 10,
            },
        ),
        Record::new(30, Event::CaptureFrame(frame(100.5))),
        Record::new(10, Event::CaptureFrame(frame(-1512.0))),
        Record::new(20, Event::Move { x: 1.0, y: 2.0 }),
    ];
    let (bytes, _) = encode(&records);
    let track = parse(&bytes).unwrap();
    assert_eq!(track.records, records);
    assert_eq!(
        track.capture_frames(),
        vec![(10, frame(-1512.0)), (30, frame(100.5))]
    );
    let mut out = Vec::new();
    dump_jsonl(&track, &mut out, &DumpOptions::default()).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains(r#""k":"capture_frame""#), "{text}");
    assert!(
        text.contains(r#""rect":[100.5,25.0,1512.0,982.0]"#),
        "{text}"
    );
}

/// A reader from before M3 knows kinds 1 to 9 only. The record is framed
/// like every other one, so such a reader keeps it as an unknown kind and
/// reads on. Simulated here by renaming the kind byte to one no build knows.
#[test]
fn a_reader_that_does_not_know_capture_frame_reads_past_it() {
    let records = vec![
        Record::new(1, Event::Move { x: 1.0, y: 2.0 }),
        Record::new(2, Event::CaptureFrame(frame(0.0))),
        Record::new(3, Event::Mark(Mark::Marker(None))),
    ];
    let (mut bytes, ends) = encode(&records);
    let kind_at = ends[0] + 4;
    assert_eq!(bytes[kind_at], kind::CAPTURE_FRAME);
    bytes[kind_at] = 250;
    let track = parse(&bytes).unwrap();
    assert_eq!(track.records.len(), 3);
    assert!(matches!(
        &track.records[1].event,
        Event::Unknown { kind: 250, payload } if payload.len() == 40
    ));
    assert_eq!(track.records[2], records[2]);
    assert_eq!(track.trailing_bytes, 0);
}

/// A later version may append fields to the record: they are ignored.
#[test]
fn a_longer_capture_frame_payload_still_reads() {
    let mut payload = Vec::new();
    Event::CaptureFrame(frame(7.0)).encode_payload(&mut payload);
    payload.extend_from_slice(&[1, 2, 3, 4]);
    let event = Event::decode(kind::CAPTURE_FRAME, &payload).unwrap();
    assert_eq!(event, Event::CaptureFrame(frame(7.0)));
    assert!(Event::decode(kind::CAPTURE_FRAME, &payload[..39]).is_none());
}
