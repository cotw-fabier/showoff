//! The `Destination` trait and the table destinations register in
//! (spec section 5.6).

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use crate::clipboard::Clipboard;
use crate::encode::Format;
use crate::error::DestError;
use crate::file::{FileDest, write_replace};

/// A finished export: encoded bytes, a file holding them, or both.
#[derive(Clone, Debug)]
pub struct Export {
    /// Format of the bytes and the file.
    pub format: Format,
    /// The encoded media in memory.
    pub bytes: Option<Arc<[u8]>>,
    /// A file that already holds the same media (the capture in its bundle,
    /// or an earlier save). The clipboard adds it as a file reference.
    pub file: Option<PathBuf>,
    /// When the capture was made; names a saved file.
    pub created_unix_ms: i64,
    /// An exact path to write, replacing what is there (a save panel's
    /// answer). Without it the file destination names the file itself.
    pub target_path: Option<PathBuf>,
}

impl Export {
    /// An export held in memory.
    pub fn from_bytes(format: Format, bytes: impl Into<Arc<[u8]>>, created_unix_ms: i64) -> Self {
        Self {
            format,
            bytes: Some(bytes.into()),
            file: None,
            created_unix_ms,
            target_path: None,
        }
    }

    /// An export that is already a file on disk.
    pub fn from_file(format: Format, file: impl Into<PathBuf>, created_unix_ms: i64) -> Self {
        Self {
            format,
            bytes: None,
            file: Some(file.into()),
            created_unix_ms,
            target_path: None,
        }
    }

    /// Adds the file that holds the same media.
    pub fn with_file(mut self, file: impl Into<PathBuf>) -> Self {
        self.file = Some(file.into());
        self
    }

    /// Sets the exact path the file destination writes.
    pub fn to_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.target_path = Some(path.into());
        self
    }

    fn load(&self) -> Result<Arc<[u8]>, DestError> {
        if let Some(bytes) = &self.bytes {
            return Ok(Arc::clone(bytes));
        }
        match &self.file {
            Some(file) => std::fs::read(file)
                .map(Arc::from)
                .map_err(|e| DestError::io(file, e)),
            None => Err(DestError::Unsupported(
                "export has neither bytes nor a file".into(),
            )),
        }
    }
}

/// Where an export ended up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// The file written, for destinations that write one.
    pub path: Option<PathBuf>,
    /// A share link, for upload destinations (none in v1).
    pub url: Option<String>,
}

/// Progress callback: a fraction from 0 to 1, called on the sending task.
pub type Progress<'a> = &'a (dyn Fn(f32) + Send + Sync);

/// The future a destination returns.
pub type SendFuture<'a> = Pin<Box<dyn Future<Output = Result<Sent, DestError>> + Send + 'a>>;

/// Somewhere a finished export can go.
///
/// The trait is object-safe so destinations can sit in a table; `send`
/// therefore returns a boxed future instead of being an `async fn`. The two
/// built-in destinations do their (short, blocking) work on first poll.
pub trait Destination: Send + Sync {
    /// Stable id: the `destination` string of the `export.run` op.
    fn id(&self) -> &str;

    /// Sends the export, reporting progress as it goes.
    fn send<'a>(&'a self, export: &'a Export, progress: Progress<'a>) -> SendFuture<'a>;
}

impl Destination for Clipboard {
    fn id(&self) -> &str {
        Clipboard::ID
    }

    fn send<'a>(&'a self, export: &'a Export, progress: Progress<'a>) -> SendFuture<'a> {
        Box::pin(async move {
            progress(0.0);
            let bytes = export.load()?;
            self.put_image(export.format, &bytes, export.file.as_deref())?;
            progress(1.0);
            Ok(Sent::default())
        })
    }
}

impl Destination for FileDest {
    fn id(&self) -> &str {
        FileDest::ID
    }

    fn send<'a>(&'a self, export: &'a Export, progress: Progress<'a>) -> SendFuture<'a> {
        Box::pin(async move {
            progress(0.0);
            let path = match (&export.target_path, &export.bytes, &export.file) {
                (Some(target), _, _) => {
                    write_replace(target, &export.load()?)?;
                    target.clone()
                }
                (None, Some(bytes), _) => {
                    self.save(bytes, export.format, export.created_unix_ms)?
                }
                (None, None, Some(file)) => {
                    self.save_copy(file, export.format, export.created_unix_ms)?
                }
                (None, None, None) => {
                    return Err(DestError::Unsupported(
                        "export has neither bytes nor a file".into(),
                    ));
                }
            };
            progress(1.0);
            Ok(Sent {
                path: Some(path),
                url: None,
            })
        })
    }
}

/// The table of destinations, keyed by id.
#[derive(Clone, Default)]
pub struct Destinations {
    table: BTreeMap<String, Arc<dyn Destination>>,
}

impl Destinations {
    /// An empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// The v1 table: `clipboard`, and `file` saving into `export_dir`.
    pub fn with_defaults(export_dir: impl Into<PathBuf>) -> Self {
        let mut table = Self::new();
        table.register(Arc::new(Clipboard::new()));
        table.register(Arc::new(FileDest::new(export_dir)));
        table
    }

    /// Adds a destination, replacing any registered under the same id (so
    /// the file destination can be swapped when the export directory
    /// setting changes). Returns the one replaced.
    pub fn register(&mut self, destination: Arc<dyn Destination>) -> Option<Arc<dyn Destination>> {
        self.table.insert(destination.id().to_owned(), destination)
    }

    /// Looks a destination up by id.
    pub fn get(&self, id: &str) -> Option<Arc<dyn Destination>> {
        self.table.get(id).cloned()
    }

    /// The registered ids, sorted.
    pub fn ids(&self) -> Vec<&str> {
        self.table.keys().map(String::as_str).collect()
    }

    /// Sends an export to the destination registered under `id`.
    pub async fn send(
        &self,
        id: &str,
        export: &Export,
        progress: Progress<'_>,
    ) -> Result<Sent, DestError> {
        let destination = self
            .get(id)
            .ok_or_else(|| DestError::UnknownDestination(id.to_owned()))?;
        destination.send(export, progress).await
    }
}

impl std::fmt::Debug for Destinations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Destinations")
            .field("ids", &self.ids())
            .finish()
    }
}
