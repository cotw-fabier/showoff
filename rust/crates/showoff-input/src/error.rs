//! The crate's error type.

use std::path::PathBuf;

/// What reading, repairing or recording an input track can fail with.
#[derive(Debug, thiserror::Error)]
pub enum InputError {
    /// A file operation failed.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The file does not start with a SOIT header, or the header is cut
    /// short. Nothing in it can be read.
    #[error("not an input track: {0}")]
    NotATrack(String),
    /// The file is a newer SOIT version than this build reads.
    #[error("input track version {0} is newer than this build reads (1)")]
    UnsupportedVersion(u16),
    /// A thread the recorder needs could not be started.
    #[error("input recorder: {0}")]
    Start(String),
}

impl InputError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
