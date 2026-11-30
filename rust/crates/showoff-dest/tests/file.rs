//! The file destination, the name template and the destination table.
// Test code: helpers outside `#[test]` functions unwrap too.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;
use std::future::Future;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use proptest::prelude::*;
use showoff_dest::{
    DEFAULT_NAME_TEMPLATE, DestError, Destination, Destinations, Export, FileDest, Format,
    LocalTime, Sent, local_time, render_name, write_new, write_replace,
};

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(out) = future.as_mut().poll(&mut cx) {
            return out;
        }
    }
}

const AT: LocalTime = LocalTime {
    year: 2026,
    month: 11,
    day: 30,
    hour: 15,
    minute: 35,
    second: 7,
};

#[test]
fn default_template_matches_the_spec() {
    assert_eq!(
        render_name(DEFAULT_NAME_TEMPLATE, AT),
        "ShowOff 2026-11-30 at 15.35.07"
    );
}

#[test]
fn local_time_is_consistent_with_the_template() {
    // Whatever the zone, two instants a day apart differ by one calendar day
    // or share the clock time; and the fields are in range.
    let t = local_time(1_796_052_907_000);
    assert!((1..=12).contains(&t.month) && (1..=31).contains(&t.day));
    assert!(t.hour < 24 && t.minute < 60 && t.second <= 60);
    assert!(t.year >= 2026);
    assert_eq!(
        local_time(1_796_052_907_999),
        t,
        "milliseconds do not round up"
    );
}

#[test]
fn collisions_get_numbered_and_nothing_is_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let dest = FileDest::new(dir.path().join("exports"));
    let a = dest.save(b"first", Format::Png, 0).unwrap();
    let b = dest.save(b"second", Format::Png, 0).unwrap();
    let c = dest.save(b"third", Format::Png, 0).unwrap();
    let stem = dest.file_stem(0);
    assert_eq!(
        a.file_name().unwrap().to_str().unwrap(),
        format!("{stem}.png")
    );
    assert_eq!(
        b.file_name().unwrap().to_str().unwrap(),
        format!("{stem} (2).png")
    );
    assert_eq!(
        c.file_name().unwrap().to_str().unwrap(),
        format!("{stem} (3).png")
    );
    assert_eq!(std::fs::read(&a).unwrap(), b"first");
    assert_eq!(std::fs::read(&b).unwrap(), b"second");
    assert_eq!(std::fs::read(&c).unwrap(), b"third");
    // A different extension is a different name.
    let j = dest.save(b"jpeg", Format::Jpeg, 0).unwrap();
    assert_eq!(
        j.file_name().unwrap().to_str().unwrap(),
        format!("{stem}.jpg")
    );
    // No temporary files left behind.
    let leftovers: Vec<_> = std::fs::read_dir(dest.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn concurrent_saves_never_share_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let dest = Arc::new(FileDest::new(dir.path()));
    let handles: Vec<_> = (0..16u8)
        .map(|i| {
            let dest = Arc::clone(&dest);
            std::thread::spawn(move || {
                let body = vec![i; 4096];
                (dest.save(&body, Format::Png, 0).unwrap(), body)
            })
        })
        .collect();
    let mut seen = HashSet::new();
    for handle in handles {
        let (path, body) = handle.join().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), body, "{}", path.display());
        assert!(seen.insert(path));
    }
    assert_eq!(seen.len(), 16);
}

#[test]
fn a_failed_write_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let result = write_new(dir.path(), "x", "png", |file| {
        file.write_all(b"partial")?;
        Err(std::io::Error::other("disk on fire"))
    });
    assert!(matches!(result, Err(DestError::Io { .. })));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn write_replace_replaces_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub/out.png");
    write_replace(&path, b"one").unwrap();
    write_replace(&path, b"two").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"two");
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn the_table_routes_by_id() {
    let dir = tempfile::tempdir().unwrap();
    let table = Destinations::with_defaults(dir.path());
    assert_eq!(table.ids(), ["clipboard", "file"]);

    let steps = AtomicU32::new(0);
    let progress = |fraction: f32| {
        assert!((0.0..=1.0).contains(&fraction));
        steps.fetch_add(1, Ordering::Relaxed);
    };
    let export = Export::from_bytes(Format::WebP, b"webp bytes".to_vec(), 0);
    let sent = block_on(table.send("file", &export, &progress)).unwrap();
    let path = sent.path.unwrap();
    assert_eq!(path.extension().unwrap(), "webp");
    assert_eq!(std::fs::read(&path).unwrap(), b"webp bytes");
    assert!(sent.url.is_none());
    assert!(steps.load(Ordering::Relaxed) >= 2);

    let missing = block_on(table.send("photos", &export, &|_| {}));
    assert!(matches!(missing, Err(DestError::UnknownDestination(id)) if id == "photos"));
}

#[test]
fn file_destination_copies_a_source_file_and_honours_an_exact_path() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("capture.png");
    std::fs::write(&source, b"png from the bundle").unwrap();
    let dest = FileDest::new(dir.path().join("out"));

    let export = Export::from_file(Format::Png, &source, 0);
    let first = block_on(dest.send(&export, &|_| {})).unwrap().path.unwrap();
    let second = block_on(dest.send(&export, &|_| {})).unwrap().path.unwrap();
    assert_ne!(first, second);
    assert_eq!(std::fs::read(&second).unwrap(), b"png from the bundle");
    assert_eq!(
        std::fs::read(&source).unwrap(),
        b"png from the bundle",
        "source untouched"
    );

    let chosen = dir.path().join("picked/name.png");
    std::fs::create_dir_all(chosen.parent().unwrap()).unwrap();
    std::fs::write(&chosen, b"old").unwrap();
    let sent = block_on(dest.send(&export.clone().to_path(&chosen), &|_| {})).unwrap();
    assert_eq!(
        sent,
        Sent {
            path: Some(chosen.clone()),
            url: None
        }
    );
    assert_eq!(std::fs::read(&chosen).unwrap(), b"png from the bundle");
}

#[test]
fn an_empty_export_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut export = Export::from_bytes(Format::Png, Vec::new(), 0);
    export.bytes = None;
    let result = block_on(FileDest::new(dir.path()).send(&export, &|_| {}));
    assert!(matches!(result, Err(DestError::Unsupported(_))));
}

struct Upload;
impl Destination for Upload {
    fn id(&self) -> &str {
        "upload"
    }
    fn send<'a>(
        &'a self,
        _export: &'a Export,
        _progress: showoff_dest::Progress<'a>,
    ) -> showoff_dest::SendFuture<'a> {
        Box::pin(async {
            Ok(Sent {
                path: None,
                url: Some("https://example.invalid/abc".into()),
            })
        })
    }
}

#[test]
fn a_new_destination_is_one_table_entry() {
    let mut table = Destinations::new();
    assert!(table.register(Arc::new(Upload)).is_none());
    assert!(
        table.register(Arc::new(Upload)).is_some(),
        "same id replaces"
    );
    let export = Export::from_bytes(Format::Png, Vec::new(), 0);
    let sent = block_on(table.send("upload", &export, &|_| {})).unwrap();
    assert_eq!(sent.url.as_deref(), Some("https://example.invalid/abc"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn rendered_names_are_one_safe_path_component(
        template in "[ -~/:\\t.{}a-z]{0,40}",
        month in 1u32..=12, day in 1u32..=31, hour in 0u32..24, minute in 0u32..60,
    ) {
        let name = render_name(&template, LocalTime { year: 2026, month, day, hour, minute, second: 0 });
        prop_assert!(!name.is_empty());
        prop_assert!(!name.contains('/') && !name.contains(':'));
        prop_assert!(!name.starts_with('.'));
        prop_assert!(!name.chars().any(char::is_control));
    }

    #[test]
    fn every_save_is_a_new_file_with_its_own_content(
        bodies in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..64), 1..12),
        preexisting in 0usize..4,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let dest = FileDest::new(dir.path());
        let stem = dest.file_stem(0);
        // Files that were there first must survive untouched.
        let mut guarded = Vec::new();
        for n in 0..preexisting {
            let name = if n == 0 { format!("{stem}.png") } else { format!("{stem} ({}).png", n + 1) };
            let path = dir.path().join(name);
            std::fs::write(&path, b"mine").unwrap();
            guarded.push(path);
        }
        let mut written = HashSet::new();
        for body in &bodies {
            let path = dest.save(body, Format::Png, 0).unwrap();
            prop_assert_eq!(&std::fs::read(&path).unwrap(), body);
            prop_assert!(!guarded.contains(&path));
            prop_assert!(written.insert(path));
        }
        for path in &guarded {
            prop_assert_eq!(std::fs::read(path).unwrap(), b"mine");
        }
        prop_assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), preexisting + bodies.len());
    }
}
