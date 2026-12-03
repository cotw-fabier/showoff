//! Wave 20261203081857: text from a capture. `capture.take {copy_text}`
//! and `capture.text`, over a fake recognizer (the real one is tested in
//! `showoff-ocr` against generated pictures).

use super::*;
use crate::services::{TextImage, TextService};
use showoff_types::{CaptureTextRequest, TextLine};

/// What the fake recognizer was handed.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Seen {
    /// Pixels of this size.
    Pixels(u32, u32),
    /// These encoded bytes.
    Encoded(Vec<u8>),
}

/// Finds `lines` in whatever it is given, or fails with `engine` when
/// `broken`; says it cannot read at all when `unavailable`.
#[derive(Default)]
pub(super) struct FakeText {
    pub(super) lines: Mutex<Vec<TextLine>>,
    pub(super) seen: Mutex<Vec<Seen>>,
    pub(super) broken: AtomicBool,
    pub(super) unavailable: AtomicBool,
}

impl TextService for FakeText {
    fn available(&self) -> bool {
        !self.unavailable.load(Ordering::SeqCst)
    }
    fn recognize(&self, image: TextImage) -> BoxFuture<'_, Result<Vec<TextLine>, CoreError>> {
        Box::pin(async move {
            self.seen.lock().push(match image {
                TextImage::Pixels(image) => Seen::Pixels(image.width_px, image.height_px),
                TextImage::Encoded(bytes) => Seen::Encoded(bytes.to_vec()),
            });
            if self.broken.load(Ordering::SeqCst) {
                return Err(CoreError::new(ErrorCode::Engine, "vision"));
            }
            Ok(self.lines.lock().clone())
        })
    }
}

fn line(text: &str, y: f64) -> TextLine {
    TextLine {
        text: text.to_owned(),
        bounds: Rect {
            x: 0.1,
            y,
            w: 0.5,
            h: 0.1,
        },
        confidence: 0.9,
    }
}

fn two_lines() -> Vec<TextLine> {
    vec![line("Hello", 0.1), line("World", 0.5)]
}

fn finished(events: &mut broadcast::Receiver<Event>) -> (bool, Option<u32>) {
    let found = drain(events).into_iter().find_map(|event| match event {
        Event::CaptureFinished {
            copied, text_lines, ..
        } => Some((copied, text_lines)),
        _ => None,
    });
    found.unwrap()
}

fn take_text(copy: Option<bool>, copy_text: Option<bool>) -> TakeRequest {
    TakeRequest {
        copy,
        copy_text,
        ..take(region())
    }
}

#[tokio::test]
async fn copy_text_puts_the_text_on_the_clipboard_in_place_of_the_picture() {
    let fakes = with_fakes();
    *fakes.text.lines.lock() = two_lines();
    let mut events = fakes.core.subscribe();
    let item = fakes.core.take(take_text(None, Some(true))).await.unwrap();
    assert_eq!(finished(&mut events), (true, Some(2)));
    assert_eq!(*fakes.export.texts.lock(), ["Hello\nWorld"]);
    assert!(fakes.export.clipboard.lock().is_empty(), "no picture");
    // The still is read as captured, and kept as usual.
    assert_eq!(*fakes.text.seen.lock(), [Seen::Pixels(2, 1)]);
    assert_eq!(fakes.core.library_get(item.id).await.unwrap().width_px, 2);

    // Also when `copy` is off: asking for the text asks for the clipboard.
    fakes.export.texts.lock().clear();
    fakes
        .core
        .take(take_text(Some(false), Some(true)))
        .await
        .unwrap();
    assert_eq!(finished(&mut events), (true, Some(2)));
    assert_eq!(*fakes.export.texts.lock(), ["Hello\nWorld"]);
    assert!(fakes.export.clipboard.lock().is_empty());
}

#[tokio::test]
async fn the_setting_decides_when_the_request_does_not() {
    let fakes = with_fakes();
    *fakes.text.lines.lock() = two_lines();
    let mut events = fakes.core.subscribe();
    // Off by default: nothing is read and the event has no text_lines.
    fakes.core.take(take(region())).await.unwrap();
    assert_eq!(finished(&mut events), (true, None));
    assert!(fakes.text.seen.lock().is_empty());
    assert_eq!(fakes.export.clipboard.lock().len(), 1);

    fakes
        .core
        .set_settings(&json!({"still_copy_text": true}))
        .await
        .unwrap();
    fakes.core.take(take(region())).await.unwrap();
    assert_eq!(finished(&mut events), (true, Some(2)));
    assert_eq!(fakes.export.texts.lock().len(), 1);
    // The request overrides the setting.
    fakes.core.take(take_text(None, Some(false))).await.unwrap();
    assert_eq!(finished(&mut events), (true, None));
    assert_eq!(fakes.text.seen.lock().len(), 1);
    assert_eq!(fakes.export.clipboard.lock().len(), 2);
}

#[tokio::test]
async fn with_no_text_found_the_clipboard_setting_applies() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    fakes.core.take(take_text(None, Some(true))).await.unwrap();
    assert_eq!(finished(&mut events), (true, Some(0)));
    assert_eq!(fakes.export.clipboard.lock().len(), 1, "the picture");
    assert!(fakes.export.texts.lock().is_empty());

    fakes
        .core
        .take(take_text(Some(false), Some(true)))
        .await
        .unwrap();
    assert_eq!(finished(&mut events), (false, Some(0)));
    assert_eq!(fakes.export.clipboard.lock().len(), 1, "nothing more");
}

#[tokio::test]
async fn text_that_cannot_be_read_leaves_the_usual_capture() {
    let fakes = with_fakes();
    *fakes.text.lines.lock() = two_lines();
    let mut events = fakes.core.subscribe();
    // The engine fails: the picture is copied, text_lines is absent.
    fakes.text.broken.store(true, Ordering::SeqCst);
    fakes.core.take(take_text(None, Some(true))).await.unwrap();
    assert_eq!(finished(&mut events), (true, None));
    assert_eq!(fakes.export.clipboard.lock().len(), 1);
    // No engine on this platform: nothing is read, same result.
    fakes.text.broken.store(false, Ordering::SeqCst);
    fakes.text.unavailable.store(true, Ordering::SeqCst);
    fakes.core.take(take_text(None, Some(true))).await.unwrap();
    assert_eq!(finished(&mut events), (true, None));
    assert_eq!(fakes.text.seen.lock().len(), 1);
    assert_eq!(fakes.export.clipboard.lock().len(), 2);
    assert!(fakes.export.texts.lock().is_empty());
}

#[tokio::test]
async fn a_fresh_text_capture_keeps_nothing() {
    let fakes = with_fakes();
    *fakes.text.lines.lock() = two_lines();
    let mut events = fakes.core.subscribe();
    let reply = fakes
        .core
        .capture_text(CaptureTextRequest {
            target: Some(region()),
            id: None,
            copy: true,
        })
        .await
        .unwrap();
    assert_eq!(reply.text, "Hello\nWorld");
    assert_eq!(reply.lines, two_lines());
    assert!(reply.copied);
    assert_eq!(*fakes.export.texts.lock(), ["Hello\nWorld"]);
    assert!(fakes.export.clipboard.lock().is_empty());
    // Taken without the pointer; nothing in the library, no file, and the
    // only event is the region being remembered.
    assert_eq!(*fakes.capture.cursors.lock(), [false]);
    assert!(fakes.library.items.lock().is_empty());
    assert!(!Path::new(&fakes.core.settings().export_dir).exists());
    let events = drain(&mut events);
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(matches!(events[0], Event::SettingsChanged { .. }));
    assert!(fakes.core.settings().last_region.is_some());

    // `copy: false` reads without copying.
    let reply = fakes
        .core
        .capture_text(CaptureTextRequest {
            target: Some(Target::LastRegion),
            id: None,
            copy: false,
        })
        .await
        .unwrap();
    assert_eq!(reply.text, "Hello\nWorld");
    assert!(!reply.copied);
    assert_eq!(fakes.export.texts.lock().len(), 1);

    // No text: the clipboard is not touched.
    fakes.text.lines.lock().clear();
    let reply = fakes
        .core
        .capture_text(CaptureTextRequest {
            target: Some(Target::Display { display: 1 }),
            id: None,
            copy: true,
        })
        .await
        .unwrap();
    assert_eq!((reply.text.as_str(), reply.lines.len()), ("", 0));
    assert!(!reply.copied);
    assert_eq!(fakes.export.texts.lock().len(), 1);
}

#[tokio::test]
async fn a_library_still_is_read_from_its_stored_picture() {
    let fakes = with_fakes();
    let item = fakes.core.take(take(region())).await.unwrap();
    *fakes.text.lines.lock() = two_lines();
    let reply = fakes
        .core
        .capture_text(CaptureTextRequest {
            target: None,
            id: Some(item.id.clone()),
            copy: true,
        })
        .await
        .unwrap();
    assert_eq!(reply.text, "Hello\nWorld");
    assert!(reply.copied);
    let stored = std::fs::read(&item.media_path).unwrap();
    assert!(stored.starts_with(PNG_MAGIC));
    assert_eq!(*fakes.text.seen.lock(), [Seen::Encoded(stored)]);
    // Nothing new was captured.
    assert_eq!(fakes.capture.stills.lock().len(), 1);
}

#[tokio::test]
async fn capture_text_refusals() {
    let fakes = with_fakes();
    let code = |request: CaptureTextRequest| {
        let core = &fakes.core;
        async move { core.capture_text(request).await.unwrap_err().code }
    };
    let neither = CaptureTextRequest {
        target: None,
        id: None,
        copy: true,
    };
    assert_eq!(code(neither.clone()).await, ErrorCode::InvalidArgument);
    let both = CaptureTextRequest {
        target: Some(region()),
        id: Some("item-1".into()),
        ..neither.clone()
    };
    assert_eq!(code(both).await, ErrorCode::InvalidArgument);
    let unknown = CaptureTextRequest {
        id: Some("nope".into()),
        ..neither.clone()
    };
    assert_eq!(code(unknown).await, ErrorCode::NotFound);
    let no_last_region = CaptureTextRequest {
        target: Some(Target::LastRegion),
        ..neither.clone()
    };
    assert_eq!(code(no_last_region).await, ErrorCode::NotFound);
    let empty_region = CaptureTextRequest {
        target: Some(Target::Region {
            display: 1,
            rect: Rect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 10.0,
            },
        }),
        ..neither.clone()
    };
    assert_eq!(code(empty_region).await, ErrorCode::InvalidArgument);
    // A capture error comes back as it is.
    let gone = CaptureTextRequest {
        target: Some(Target::Window { window: 404 }),
        ..neither.clone()
    };
    assert_eq!(code(gone).await, ErrorCode::NotFound);
    // Only stills have a picture to read.
    let item = fakes.core.take(take(region())).await.unwrap();
    fakes.library.items.lock()[0].kind = CaptureKind::Video;
    let video = CaptureTextRequest {
        id: Some(item.id.clone()),
        ..neither.clone()
    };
    assert_eq!(code(video).await, ErrorCode::InvalidArgument);
    // The engine's failure is the reply's.
    fakes.library.items.lock()[0].kind = CaptureKind::Still;
    fakes.text.broken.store(true, Ordering::SeqCst);
    let still = CaptureTextRequest {
        id: Some(item.id),
        ..neither.clone()
    };
    assert_eq!(code(still).await, ErrorCode::Engine);
    // No engine: refused before anything is captured.
    fakes.text.unavailable.store(true, Ordering::SeqCst);
    let stills = fakes.capture.stills.lock().len();
    let fresh = CaptureTextRequest {
        target: Some(region()),
        ..neither
    };
    assert_eq!(code(fresh).await, ErrorCode::Unsupported);
    assert_eq!(fakes.capture.stills.lock().len(), stills);
    assert!(fakes.export.texts.lock().is_empty());
}

#[tokio::test]
async fn the_text_shortcut_round_trips() {
    let fakes = with_fakes();
    let settings = fakes
        .core
        .set_settings(&json!({"shortcut_text_open": "cmd+shift+7", "still_copy_text": true}))
        .await
        .unwrap();
    assert_eq!(settings.shortcut_text_open.as_deref(), Some("cmd+shift+7"));
    assert!(settings.still_copy_text);
    let settings = fakes
        .core
        .set_settings(&json!({"shortcut_text_open": null}))
        .await
        .unwrap();
    assert_eq!(settings.shortcut_text_open, None);
}
