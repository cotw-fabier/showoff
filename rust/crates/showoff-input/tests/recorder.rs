//! The live recorder, briefly, with keys off. Nothing is posted: whatever
//! the pointer does during the run is what gets recorded.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use showoff_input::{
    Event, InputOptions, InputRecorder, Mark, Permission, host_ns, permission_status, read,
};

fn check(recorder: InputRecorder, path: &std::path::Path) {
    let t = host_ns();
    recorder.video_start(t);
    std::thread::sleep(Duration::from_millis(300));
    recorder.mark(Mark::Pause);
    recorder.mark(Mark::Resume);
    recorder.mark(Mark::Marker(Some("here".into())));
    // Long enough for one flush to have happened on its own.
    std::thread::sleep(Duration::from_millis(1200));
    let on_disk_before_stop = std::fs::metadata(path).unwrap().len();
    let summary = recorder.stop().unwrap();
    assert!(summary.write_error.is_none());
    assert_eq!(summary.keys, 0);
    assert!(
        on_disk_before_stop > 32,
        "the once-a-second flush wrote records"
    );

    let track = read(path).unwrap();
    assert_eq!(track.trailing_bytes, 0);
    assert_eq!(track.records.len() as u64, summary.records);
    assert_eq!(std::fs::metadata(path).unwrap().len(), summary.bytes);
    assert!(track.records.iter().all(|r| !r.event.is_keyboard()));
    assert_eq!(track.video_start(), Some(t));
    // The first record is the starting position.
    assert!(matches!(track.records[0].event, Event::Move { .. }));
    let marks: Vec<&Mark> = track
        .records
        .iter()
        .filter_map(|r| match &r.event {
            Event::Mark(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(
        marks,
        vec![
            &Mark::Pause,
            &Mark::Resume,
            &Mark::Marker(Some("here".into()))
        ]
    );
    // Every cursor record names an image defined before it.
    let mut defined = std::collections::HashSet::new();
    for record in &track.records {
        match &record.event {
            Event::CursorDef { id, png, .. } => {
                assert!(png.starts_with(b"\x89PNG"));
                assert!(defined.insert(*id), "each image is stored once");
            }
            Event::Cursor { id } => assert!(defined.contains(id)),
            _ => {}
        }
    }
    assert_eq!(defined.len() as u64, summary.cursor_images);
    // On a machine with a display there is a cursor to see.
    if summary.cursor_images == 0 {
        eprintln!("note: no system cursor image was readable");
    }
}

#[test]
fn records_the_cursor_without_a_tap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.soit");
    let recorder = InputRecorder::start_without_tap(&path, InputOptions::default()).unwrap();
    assert!(!recorder.has_tap());
    check(recorder, &path);
}

#[test]
fn records_with_the_tap_when_permitted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.soit");
    let options = InputOptions {
        clicks: true,
        keys: false,
    };
    let recorder = InputRecorder::start(&path, options).unwrap();
    // The tap exists exactly when Input Monitoring is granted; it is never
    // requested here.
    assert_eq!(
        recorder.has_tap(),
        permission_status() == Permission::Granted
    );
    check(recorder, &path);
}

#[test]
fn dropping_without_stop_still_closes_a_readable_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.soit");
    let recorder = InputRecorder::start_without_tap(&path, InputOptions::default()).unwrap();
    recorder.mark(Mark::Marker(None));
    drop(recorder);
    let track = read(&path).unwrap();
    assert_eq!(track.trailing_bytes, 0);
    assert!(
        track
            .records
            .iter()
            .any(|r| r.event == Event::Mark(Mark::Marker(None)))
    );
}

#[test]
fn an_unwritable_path_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no/such/dir/input.soit");
    assert!(InputRecorder::start_without_tap(&path, InputOptions::default()).is_err());
}

#[test]
fn one_tap_fans_out_to_one_track_per_source() {
    use showoff_input::{CaptureFrame, MultiInputRecorder};
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..3)
        .map(|i| dir.path().join(format!("{i}.soit")))
        .collect();
    let mut rec = MultiInputRecorder::start_without_tap(&paths, InputOptions::default()).unwrap();
    assert_eq!(rec.len(), 3);
    assert!(!rec.has_tap());
    let t = host_ns();
    let frame = |x: f64| CaptureFrame {
        x,
        y: 20.0,
        w: 640.0,
        h: 360.0,
        scale: 2.0,
    };
    for i in 0..3 {
        rec.video_start(i, t + i as u64);
        rec.capture_frame(i, t + i as u64, frame(i as f64 * 100.0));
    }
    rec.mark_at(Mark::Pause, t + 10);
    rec.mark_at(Mark::Resume, t + 20);
    // Source 1 ends early: its track is closed and gets nothing more.
    let early = rec.close(1).unwrap();
    rec.mark_at(Mark::Marker(Some("after".into())), t + 30);
    rec.capture_frame(1, t + 40, frame(999.0));
    std::thread::sleep(Duration::from_millis(100));
    let all = rec.stop().unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[1], early);
    for (i, s) in all.iter().enumerate() {
        let track = read(&paths[i]).unwrap();
        assert_eq!(track.trailing_bytes, 0);
        assert_eq!(track.records.len() as u64, s.records);
        assert_eq!(track.video_start(), Some(t + i as u64));
        let frames = track.capture_frames();
        assert_eq!(frames.len(), 1, "track {i} has only its own geometry");
        assert_eq!(frames[0].1.x, i as f64 * 100.0);
        let marks: Vec<Mark> = track
            .records
            .iter()
            .filter_map(|r| match &r.event {
                Event::Mark(m) => Some(m.clone()),
                _ => None,
            })
            .collect();
        let mut want = vec![Mark::Pause, Mark::Resume];
        if i != 1 {
            want.push(Mark::Marker(Some("after".into())));
        }
        assert_eq!(marks, want, "track {i}");
        // Every track starts with the shared starting position.
        assert!(matches!(track.records[0].event, Event::Move { .. }));
        assert!(track.records.iter().all(|r| !r.event.is_keyboard()));
    }
}

#[test]
fn a_multi_recorder_needs_a_track() {
    use showoff_input::MultiInputRecorder;
    assert!(MultiInputRecorder::start_without_tap(&[], InputOptions::default()).is_err());
}
