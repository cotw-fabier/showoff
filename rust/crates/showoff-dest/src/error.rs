//! The error type shared by encoders and destinations.

use std::path::PathBuf;

/// What can go wrong encoding an image or sending an export.
#[derive(Debug, thiserror::Error)]
pub enum DestError {
    /// The pixel buffer does not match its declared size, stride or format.
    #[error("invalid image: {0}")]
    InvalidImage(String),
    /// An encoder refused the image or failed part-way.
    #[error("encode failed: {0}")]
    Encode(String),
    /// A file could not be read or written.
    #[error("{path}: {source}")]
    Io {
        /// The file or directory the operation was about.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The system pasteboard refused the write.
    #[error("pasteboard: {0}")]
    Pasteboard(String),
    /// The export carries nothing this destination can send.
    #[error("unsupported export: {0}")]
    Unsupported(String),
    /// No destination is registered under this id.
    #[error("no destination named {0:?}")]
    UnknownDestination(String),
    /// The file is not an image ImageIO can read.
    #[error("not a readable image: {0}")]
    UnsupportedFormat(String),
    /// The image is larger than the caller allows.
    #[error("image too large: {0}")]
    TooLarge(String),
}

impl DestError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
