//! The library's error type.

use std::path::PathBuf;

/// What a library call can fail with.
#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    /// No capture has this id.
    #[error("no capture with id {0:?}")]
    NotFound(String),
    /// The id is not one this library could have issued. Ids are 1 to 64
    /// ASCII letters and digits, so they are always safe as a path component.
    #[error("invalid capture id {0:?}")]
    InvalidId(String),
    /// The call's input is unusable (no media given, not a PNG, zero size).
    #[error("invalid capture: {0}")]
    Invalid(String),
    /// A file or directory operation failed.
    #[error("{path}: {source}")]
    Io {
        /// What the operation was about.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The SQLite index failed in a way a rebuild did not cure.
    #[error("index: {0}")]
    Index(#[from] rusqlite::Error),
    /// Encoding the capture or its thumbnail failed.
    #[error(transparent)]
    Encode(#[from] showoff_dest::DestError),
    /// A manifest could not be read or does not describe its bundle.
    #[error("{path}: {message}")]
    Manifest {
        /// The manifest file.
        path: PathBuf,
        /// Why it was rejected.
        message: String,
    },
}

impl LibraryError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
