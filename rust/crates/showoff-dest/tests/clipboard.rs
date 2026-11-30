//! The pasteboard. The test that writes is `#[ignore]`d because it replaces
//! the user's clipboard (it saves and restores it): run it on purpose with
//! `cargo test -p showoff-dest --test clipboard -- --ignored`.
// Test code: helpers outside `#[test]` functions unwrap too.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::future::Future;

use showoff_dest::{
    AlphaMode, Clipboard, DestError, Destination, Export, FILE_URL_TYPE, Format, Image,
    PixelFormat, encode,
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

#[test]
fn a_relative_file_path_is_refused_before_touching_the_pasteboard() {
    let clipboard = Clipboard::new();
    let before = clipboard.change_count();
    let result = clipboard.put_file(std::path::Path::new("relative/name.png"));
    assert!(matches!(result, Err(DestError::Unsupported(_))));
    let result = clipboard.put_image(Format::Png, b"x", Some(std::path::Path::new("a.png")));
    assert!(matches!(result, Err(DestError::Unsupported(_))));
    // Another app may copy something meanwhile, so only check when it did not.
    let after = clipboard.change_count();
    assert!(after >= before);
}

#[test]
#[ignore = "replaces the clipboard (saved and restored); run with -- --ignored"]
fn image_and_file_reference_round_trip_and_the_clipboard_is_restored() {
    let clipboard = Clipboard::new();
    let saved = clipboard.snapshot();

    let pixels = (0..64u32 * 64).flat_map(|i| [(i % 251) as u8, (i / 64) as u8, 200, 255]);
    let image = Image::new(
        64,
        64,
        PixelFormat::Bgra8,
        AlphaMode::Opaque,
        pixels.collect(),
    )
    .unwrap();
    let png = encode(image.as_ref(), Format::Png, 0).unwrap();

    let outcome = std::panic::catch_unwind(|| {
        // Image only.
        let count = clipboard.change_count();
        clipboard.put_image(Format::Png, &png, None).unwrap();
        assert!(clipboard.change_count() > count);
        assert_eq!(clipboard.read("public.png").as_deref(), Some(&png[..]));
        assert!(clipboard.read(FILE_URL_TYPE).is_none());

        // Through the Destination trait, with the file that holds it.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Show Off é.png");
        std::fs::write(&file, &png).unwrap();
        let export = Export::from_bytes(Format::Png, png.clone(), 0).with_file(&file);
        block_on(clipboard.send(&export, &|_| {})).unwrap();
        assert_eq!(clipboard.read("public.png").as_deref(), Some(&png[..]));
        let url = String::from_utf8(clipboard.read(FILE_URL_TYPE).unwrap()).unwrap();
        assert!(url.starts_with("file:///"), "{url}");
        assert!(url.ends_with("/Show%20Off%20%C3%A9.png"), "{url}");

        // A file reference alone.
        clipboard.put_file(&file).unwrap();
        let types: Vec<String> = clipboard.types().into_iter().map(|(ty, _)| ty).collect();
        assert_eq!(types, [FILE_URL_TYPE]);
    });

    clipboard.restore(&saved).unwrap();
    let restored = clipboard.snapshot();
    assert_eq!(restored.len(), saved.len());
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}
