//! The macOS general pasteboard.

use std::path::Path;

use crate::encode::Format;
use crate::error::DestError;
use crate::sys;

/// Pasteboard type for a file reference, which is what Finder pastes.
pub const FILE_URL_TYPE: &str = "public.file-url";

/// Everything that was on the pasteboard, for putting it back.
///
/// Types an application promised lazily are fetched when the snapshot is
/// taken, so a snapshot of a large copy can be large.
#[derive(Clone, Debug, Default)]
pub struct ClipboardSnapshot(Vec<sys::PasteboardItem>);

impl ClipboardSnapshot {
    /// Number of pasteboard items held.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True when the pasteboard was empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The general pasteboard as an export destination.
///
/// An image goes on as one pasteboard item carrying the encoded bytes under
/// the format's type (`public.png` for PNG, which is what the system's own
/// screenshot-to-clipboard writes) and, when a file holding the same image
/// is known, a `public.file-url` beside it. Image-aware apps (Preview,
/// browsers, Slack) take the image bytes; Finder only pastes files and takes
/// the URL.
///
/// Pasteboard calls are made on the calling thread; any thread will do.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clipboard;

impl Clipboard {
    /// Registry id of this destination.
    pub const ID: &'static str = "clipboard";

    /// Creates the destination. It holds no state.
    pub fn new() -> Self {
        Self
    }

    /// Replaces the pasteboard with an encoded image and, if `file` is
    /// given, a reference to the file that holds it. `file` must be
    /// absolute.
    pub fn put_image(
        &self,
        format: Format,
        bytes: &[u8],
        file: Option<&Path>,
    ) -> Result<(), DestError> {
        let mut item = vec![(format.uti().to_owned(), bytes.to_vec())];
        if let Some(path) = file {
            item.push((FILE_URL_TYPE.to_owned(), file_url_bytes(path)?));
        }
        sys::pasteboard_write(&[item]).map_err(DestError::Pasteboard)
    }

    /// Replaces the pasteboard with a reference to a saved file, as Finder's
    /// Copy does. `path` must be absolute.
    pub fn put_file(&self, path: &Path) -> Result<(), DestError> {
        let item = vec![(FILE_URL_TYPE.to_owned(), file_url_bytes(path)?)];
        sys::pasteboard_write(&[item]).map_err(DestError::Pasteboard)
    }

    /// Copies the pasteboard's whole contents.
    pub fn snapshot(&self) -> ClipboardSnapshot {
        ClipboardSnapshot(sys::pasteboard_read())
    }

    /// Puts a snapshot back, replacing whatever is there now.
    pub fn restore(&self, snapshot: &ClipboardSnapshot) -> Result<(), DestError> {
        sys::pasteboard_write(&snapshot.0).map_err(DestError::Pasteboard)
    }

    /// The types on the first pasteboard item with their sizes in bytes.
    pub fn types(&self) -> Vec<(String, usize)> {
        sys::pasteboard_read()
            .into_iter()
            .next()
            .map(|item| {
                item.into_iter()
                    .map(|(ty, data)| (ty, data.len()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The bytes of one type on the first pasteboard item.
    pub fn read(&self, uti: &str) -> Option<Vec<u8>> {
        sys::pasteboard_read()
            .into_iter()
            .next()?
            .into_iter()
            .find(|(ty, _)| ty == uti)
            .map(|(_, data)| data)
    }

    /// The pasteboard's change counter; it moves on every write by any app.
    pub fn change_count(&self) -> i64 {
        sys::pasteboard_change_count()
    }
}

fn file_url_bytes(path: &Path) -> Result<Vec<u8>, DestError> {
    if !path.is_absolute() {
        return Err(DestError::Unsupported(format!(
            "clipboard file path must be absolute: {}",
            path.display()
        )));
    }
    Ok(sys::file_url(path).into_bytes())
}
