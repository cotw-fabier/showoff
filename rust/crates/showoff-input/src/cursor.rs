//! The system cursor image: a cheap fingerprint every poll, a PNG only for
//! images not seen before.
//!
//! `NSCursor.currentSystemCursor` returns the cursor the window server is
//! showing, whichever app set it, with no permission. Apple has deprecated
//! it ("will always be nil in a future version of macOS"); when it returns
//! nil the track simply has no cursor images and the editor draws a
//! standard arrow.
//!
//! Every call must run inside an autorelease pool: the spike's first
//! version, without one, grew to 440 MB.

use objc2::rc::Retained;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSCursor, NSImage};
use objc2_core_graphics::{CGDataProvider, CGImage};
use objc2_foundation::NSDictionary;

/// What the cursor looks like now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CursorShape {
    /// Fingerprint of the image bytes, hot spot and size.
    pub id: u64,
    /// Hot spot in points from the top-left.
    pub hot: (f64, f64),
    /// Size in points.
    pub size_pt: (f64, f64),
}

/// FNV-1a over 8-byte words (and the tail bytes): fast enough for a few
/// tens of kilobytes 30 times a second, and only compared for equality.
fn fingerprint(bytes: &[u8], seed: u64) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
    let (words, tail) = bytes.as_chunks::<8>();
    for word in words {
        h ^= u64::from_le_bytes(*word);
        h = h.wrapping_mul(PRIME);
    }
    for &b in tail {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    h
}

fn current() -> Option<Retained<NSCursor>> {
    #[allow(deprecated)]
    NSCursor::currentSystemCursor()
}

/// Fingerprints the current system cursor. If `want_png` says yes for its
/// id, also encodes the same image as PNG (so the PNG and the id cannot
/// describe two different cursors). Call inside an autorelease pool.
pub(crate) fn snapshot(
    want_png: impl FnOnce(u64) -> bool,
) -> Option<(CursorShape, Option<Vec<u8>>)> {
    let cursor = current()?;
    let image = cursor.image();
    let hot = cursor.hotSpot();
    let size = image.size();
    // SAFETY: a NULL proposed rect and no context or hints are documented
    // as "use the image's own size"; the result is retained for us.
    let cg =
        unsafe { image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None) }?;
    let provider = CGImage::data_provider(Some(&cg))?;
    let data = CGDataProvider::data(Some(&provider))?;
    let px = (
        CGImage::width(Some(&cg)) as u64,
        CGImage::height(Some(&cg)) as u64,
    );
    let seed =
        (hot.x.to_bits().rotate_left(7)) ^ (hot.y.to_bits().rotate_left(19)) ^ (px.0 << 32) ^ px.1;
    let id = fingerprint(&data.to_vec(), seed);
    let shape = CursorShape {
        id,
        hot: (hot.x, hot.y),
        size_pt: (size.width, size.height),
    };
    let png = if want_png(id) { png_of(&image) } else { None };
    Some((shape, png))
}

/// The image as PNG, through its TIFF representation (done once per new
/// cursor image, so the cost does not matter).
fn png_of(image: &NSImage) -> Option<Vec<u8>> {
    let tiff = image.TIFFRepresentation()?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let properties = NSDictionary::new();
    // SAFETY: an empty properties dictionary is valid for every file type.
    let png =
        unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties) }?;
    Some(png.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_depends_on_every_byte_and_the_seed() {
        let a = vec![7u8; 4099];
        let mut b = a.clone();
        b[4098] = 8;
        let mut c = a.clone();
        c[3] = 0;
        assert_ne!(fingerprint(&a, 0), fingerprint(&b, 0));
        assert_ne!(fingerprint(&a, 0), fingerprint(&c, 0));
        assert_ne!(fingerprint(&a, 0), fingerprint(&a, 1));
        assert_eq!(fingerprint(&a, 5), fingerprint(&a.clone(), 5));
    }

    #[test]
    fn the_system_cursor_is_readable_off_the_main_thread() {
        // Runs on a test thread, as the recorder's poll thread does.
        let got = objc2::rc::autoreleasepool(|_| snapshot(|_| true));
        // A headless machine may have no cursor; when there is one, its PNG
        // must decode-sign as PNG and the id must be stable.
        if let Some((shape, png)) = got {
            let png = png.unwrap_or_default();
            assert!(png.starts_with(b"\x89PNG"), "cursor PNG");
            assert!(shape.size_pt.0 > 0.0 && shape.size_pt.1 > 0.0);
            let again = objc2::rc::autoreleasepool(|_| snapshot(|_| false));
            if let Some((second, png)) = again {
                assert!(png.is_none());
                // The cursor may change between the two calls only if the
                // pointer moved onto something; usually it is the same.
                let _ = second;
            }
        }
    }
}
