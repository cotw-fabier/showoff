//! The library: bundles on disk, indexed by SQLite.

pub(crate) mod import;
pub(crate) mod show;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use showoff_dest::{Format, ImageRef, encode};

use crate::error::LibraryError;
use crate::index::{Index, Row, is_corruption};
use crate::manifest::{
    DOCUMENT_FILE, EDITED_FILE, EditedRef, ExportedRef, MANIFEST_FILE, MANIFEST_VERSION, Manifest,
    MediaRef, POSTER_FILE, PROJECT_FILE, STILL_FILE, THUMB_FILE, VIDEO_FILE, bundle_path,
    id_from_bundle_name, is_valid_id, manifest_stamp, write_in_bundle,
};
use crate::thumb::{ThumbWorker, png_size, write_thumb};
use crate::types::{
    DeleteMode, Disposal, Item, Kind, Listener, NewStill, NewVideo, Page, Query, Source,
    SourceKind, SyncReport, VideoMeta, VideoState,
};

/// Directory under the root that holds the bundles.
pub const LIBRARY_DIR_NAME: &str = "Library";
/// File name of the index under the root or index directory.
pub const INDEX_FILE_NAME: &str = "library-index.sqlite3";

/// Prefix of the temporary directories bundles are built in.
const TEMP_PREFIX: &str = ".tmp-";
/// A temporary directory this old was left by a crash and is removed.
const STALE_TEMP: Duration = Duration::from_secs(600);

/// Where a library lives and how it behaves.
#[derive(Clone)]
pub struct LibraryOptions {
    /// The directory holding the `<id>.showoff` bundles
    /// (`~/Pictures/ShowOff/Library` in the app).
    pub library_dir: PathBuf,
    /// The SQLite index file (under Application Support in the app). It is
    /// a cache and may be deleted at any time.
    pub index_path: PathBuf,
    /// What `delete` and `prune` do with a bundle.
    pub delete_mode: DeleteMode,
    /// Told when a background thumbnail lands.
    pub listener: Option<Listener>,
}

impl LibraryOptions {
    /// Everything under one root: bundles in `root/Library`, the index at
    /// `root/library-index.sqlite3`, deletes to the Trash, no listener.
    pub fn under(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        Self {
            library_dir: root.join(LIBRARY_DIR_NAME),
            index_path: root.join(INDEX_FILE_NAME),
            delete_mode: DeleteMode::Trash,
            listener: None,
        }
    }

    /// Sets what `delete` and `prune` do with a bundle.
    pub fn delete_mode(mut self, mode: DeleteMode) -> Self {
        self.delete_mode = mode;
        self
    }

    /// Sets the event listener.
    pub fn listener(mut self, listener: Listener) -> Self {
        self.listener = Some(listener);
        self
    }

    /// Puts the index file in another directory.
    pub fn index_dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.index_path = dir.as_ref().join(INDEX_FILE_NAME);
        self
    }
}

impl std::fmt::Debug for LibraryOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LibraryOptions")
            .field("library_dir", &self.library_dir)
            .field("index_path", &self.index_path)
            .field("delete_mode", &self.delete_mode)
            .field("listener", &self.listener.is_some())
            .finish()
    }
}

/// The capture library. Cheap to share behind an `Arc`; every method takes
/// `&self` and may be called from any thread. Calls block on file and
/// SQLite work (well under a millisecond to a few milliseconds each), so
/// async callers should use a blocking task.
pub struct Library {
    library_dir: PathBuf,
    index_path: PathBuf,
    delete_mode: DeleteMode,
    index: Mutex<Index>,
    /// Time and random part of the last id issued.
    last_id: Mutex<Option<(u64, u128)>>,
    /// Held while a manifest is read, changed and written back, so two
    /// changes to one bundle cannot lose each other.
    manifests: Mutex<()>,
    thumbs: ThumbWorker,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Library")
            .field("library_dir", &self.library_dir)
            .field("index_path", &self.index_path)
            .finish_non_exhaustive()
    }
}

/// Milliseconds since the Unix epoch, now.
pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn default_title(kind: Kind, source: &Source) -> String {
    fn named(text: &Option<String>) -> Option<&str> {
        text.as_deref().map(str::trim).filter(|t| !t.is_empty())
    }
    match (named(&source.window_title), named(&source.app)) {
        (Some(window), Some(app)) if window != app => format!("{app}: {window}"),
        (Some(window), _) => window.to_owned(),
        (None, Some(app)) => app.to_owned(),
        (None, None) => match (kind, source.kind) {
            (Kind::Still, SourceKind::Display) => "Display capture".to_owned(),
            (Kind::Still, SourceKind::Region) => "Region capture".to_owned(),
            (Kind::Still, SourceKind::Window) => "Window capture".to_owned(),
            (Kind::Video, SourceKind::Display) => "Display recording".to_owned(),
            (Kind::Video, SourceKind::Region) => "Region recording".to_owned(),
            (Kind::Video, SourceKind::Window) => "Window recording".to_owned(),
            (Kind::Still, SourceKind::Import) => "Imported image".to_owned(),
            (Kind::Video, SourceKind::Import) => "Imported video".to_owned(),
            (Kind::Storyboard, _) => "Storyboard".to_owned(),
            (Kind::Show, _) => "Show".to_owned(),
        },
    }
}

impl Library {
    /// Opens the library under `root` with [`LibraryOptions::under`].
    pub fn open(root: impl AsRef<Path>) -> Result<Self, LibraryError> {
        Self::open_with(LibraryOptions::under(root))
    }

    /// Opens a library, creating its directories. The index is created if
    /// missing, replaced if SQLite cannot use it, and in every case
    /// reconciled with the bundles on disk before this returns. Bundles
    /// without a thumbnail get one in the background.
    pub fn open_with(options: LibraryOptions) -> Result<Self, LibraryError> {
        let LibraryOptions {
            library_dir,
            index_path,
            delete_mode,
            listener,
        } = options;
        fs::create_dir_all(&library_dir).map_err(|e| LibraryError::io(&library_dir, e))?;
        if let Some(parent) = index_path.parent() {
            fs::create_dir_all(parent).map_err(|e| LibraryError::io(parent, e))?;
        }
        let (index, _fresh) = Index::open(&index_path, &library_dir)?;
        let library = Self {
            library_dir,
            index_path,
            delete_mode,
            index: Mutex::new(index),
            last_id: Mutex::new(None),
            manifests: Mutex::new(()),
            thumbs: ThumbWorker::start(listener),
        };
        library.remove_stale_temp_dirs();
        library.sync()?;
        library.queue_missing_thumbnails();
        Ok(library)
    }

    /// The directory holding the bundles.
    pub fn library_dir(&self) -> &Path {
        &self.library_dir
    }

    /// The index file.
    pub fn index_path(&self) -> &Path {
        &self.index_path
    }

    fn lock_index(&self) -> MutexGuard<'_, Index> {
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs an index operation; if SQLite reports the file corrupt, replaces
    /// the index, refills it from the bundles and runs the operation again.
    fn with_index<T>(
        &self,
        work: impl Fn(&mut Index) -> rusqlite::Result<T>,
    ) -> Result<T, LibraryError> {
        let mut index = self.lock_index();
        match work(&mut index) {
            Ok(value) => Ok(value),
            Err(e) if is_corruption(&e) => {
                log::warn!("index corrupt ({e}); rebuilding from the bundles");
                *index = Index::recreate(&self.index_path, &self.library_dir)?;
                self.sync_locked(&mut index)?;
                Ok(work(&mut index)?)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn item(&self, row: Row) -> Item {
        let bundle = bundle_path(&self.library_dir, &row.id);
        let thumb = bundle.join(THUMB_FILE);
        let source = bundle.join(&row.media_file);
        // The edited picture stands in for the source once it exists.
        let edited = row
            .edited_media
            .filter(|_| row.edited)
            .map(|(file, w, h)| (bundle.join(file), w, h))
            .filter(|(path, _, _)| path.is_file());
        let (media_path, width_px, height_px) =
            edited.unwrap_or_else(|| (source.clone(), row.width_px, row.height_px));
        Item {
            media_path,
            source_path: source,
            thumb_ready: thumb.is_file(),
            thumb_path: thumb,
            bundle_path: bundle,
            id: row.id,
            kind: row.kind,
            created_unix_ms: row.created_unix_ms,
            width_px,
            height_px,
            scale: row.scale,
            title: row.title,
            source: row.source,
            edited: row.edited,
            bytes: row.bytes,
            state: row.state,
            duration_ms: row.duration_ms,
            recovered: row.recovered,
            tracks: row.tracks,
            markers: row.markers,
            edited_unix_ms: row.edited_unix_ms,
            exported: row.exported.map(|(path, at)| (PathBuf::from(path), at)),
            slides: row.slides,
            scenes: row.scenes,
        }
    }

    /// Whether an indexed item is still on disk: its media, or for a
    /// recording in progress (whose media may not exist yet) its manifest.
    fn is_present(item: &Item) -> bool {
        if item.state == Some(VideoState::Recording) {
            item.bundle_path.join(MANIFEST_FILE).is_file()
        } else {
            item.source_path.is_file()
        }
    }

    /// A ULID whose time part is the capture time, so ids sort as captures
    /// do. Ids made for the same millisecond count upwards from a random
    /// start, which keeps them in the order they were made.
    fn new_id(&self, created_unix_ms: i64) -> String {
        let ms = u64::try_from(created_unix_ms).unwrap_or(0) & ((1 << 48) - 1);
        let mut last = self.last_id.lock().unwrap_or_else(PoisonError::into_inner);
        let random = match *last {
            Some((last_ms, last_random)) if last_ms == ms => last_random.wrapping_add(1),
            // Clear the top bit so counting upwards cannot overflow 80 bits.
            _ => ulid::Ulid::new().random() >> 1,
        };
        *last = Some((ms, random));
        ulid::Ulid::from_parts(ms, random).to_string()
    }

    /// Adds a still and returns it.
    ///
    /// The bundle is assembled in a hidden temporary directory and renamed
    /// into place, so the list never shows a half-written capture and a
    /// crash leaves at most a temporary directory that the next open
    /// removes. The thumbnail is made on a background thread afterwards:
    /// the returned item has `thumb_ready == false` and its `thumb_path`
    /// says where the file will appear; the listener gets
    /// [`crate::LibraryEvent::ThumbnailReady`] when it has.
    pub fn add_still(&self, still: NewStill) -> Result<Item, LibraryError> {
        let NewStill {
            png,
            pixels,
            scale,
            title,
            source,
            created_unix_ms,
            original,
        } = still;
        let (width_px, height_px, png) = match (png, &pixels) {
            (Some(png), Some(image)) => {
                image.as_ref().validate()?;
                (image.width_px, image.height_px, png)
            }
            (Some(png), None) => {
                let (w, h) = png_size(&png)
                    .ok_or_else(|| LibraryError::Invalid("the media is not a PNG".into()))?;
                (w, h, png)
            }
            (None, Some(image)) => {
                let encoded = encode(image.as_ref(), Format::Png, 0)?;
                (image.width_px, image.height_px, Arc::from(encoded))
            }
            (None, None) => {
                return Err(LibraryError::Invalid(
                    "neither a PNG nor pixels given".into(),
                ));
            }
        };
        if !(scale.is_finite() && scale > 0.0) {
            return Err(LibraryError::Invalid(format!(
                "scale {scale} is not a positive number"
            )));
        }
        let created_unix_ms = created_unix_ms.unwrap_or_else(now_unix_ms);
        let id = self.new_id(created_unix_ms);
        let manifest = Manifest {
            version: MANIFEST_VERSION,
            id: id.clone(),
            kind: Kind::Still,
            created_unix_ms,
            width_px,
            height_px,
            scale,
            title: title
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| default_title(Kind::Still, &source)),
            source,
            edited: false,
            media: MediaRef {
                file: STILL_FILE.to_owned(),
                bytes: png.len() as u64,
            },
            document: None,
            edited_media: None,
            state: None,
            duration_ms: None,
            recovered: false,
            tracks: None,
            markers: None,
            poster: None,
            edited_unix_ms: None,
            exported: None,
            slides: None,
            scenes: None,
            extra: serde_json::Map::new(),
        };

        fs::create_dir_all(&self.library_dir)
            .map_err(|e| LibraryError::io(&self.library_dir, e))?;
        let temp = self.library_dir.join(format!("{TEMP_PREFIX}{id}"));
        let bundle = bundle_path(&self.library_dir, &id);
        let assembled = fs::create_dir(&temp)
            .and_then(|()| fs::write(temp.join(STILL_FILE), &png[..]))
            .map_err(|e| LibraryError::io(&temp, e))
            .and_then(|()| match &original {
                Some(original) => import::copy_original(&temp, original),
                None => Ok(()),
            })
            .and_then(|()| manifest.write(&temp))
            .and_then(|()| fs::rename(&temp, &bundle).map_err(|e| LibraryError::io(&bundle, e)));
        if let Err(e) = assembled {
            let _ = fs::remove_dir_all(&temp);
            return Err(e);
        }

        let row = Row::from_manifest(&manifest);
        let stamp = manifest_stamp(&bundle).unwrap_or((0, 0));
        // The capture is safe on disk whatever the index says; an index
        // failure here is repaired by the next sync, not reported as a
        // failed capture.
        if let Err(e) = self.with_index(|index| index.upsert(&row, stamp)) {
            log::error!("capture {id} saved but not indexed: {e}");
        }
        self.thumbs.queue(id, bundle, pixels);
        Ok(self.item(row))
    }

    /// Starts a video: creates its bundle with a manifest in state
    /// `recording` and returns the item and the bundle directory, into
    /// which the recorder writes `recording.mp4` and `input.soit`
    /// ([`crate::VIDEO_FILE`], [`crate::INPUT_FILE`]) from the first frame.
    ///
    /// The bundle appears whole (manifest included) or not at all. A
    /// recording in progress is not listed, but `get` finds it and
    /// [`Library::unfinished`] reports it after a crash.
    pub fn begin_video(&self, video: NewVideo) -> Result<(Item, PathBuf), LibraryError> {
        let NewVideo {
            width_px,
            height_px,
            scale,
            title,
            source,
            created_unix_ms,
        } = video;
        if width_px == 0 || height_px == 0 {
            return Err(LibraryError::Invalid("zero-sized video".into()));
        }
        if !(scale.is_finite() && scale > 0.0) {
            return Err(LibraryError::Invalid(format!(
                "scale {scale} is not a positive number"
            )));
        }
        let created_unix_ms = created_unix_ms.unwrap_or_else(now_unix_ms);
        let id = self.new_id(created_unix_ms);
        let manifest = Manifest {
            version: MANIFEST_VERSION,
            id: id.clone(),
            kind: Kind::Video,
            created_unix_ms,
            width_px,
            height_px,
            scale,
            title: title
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| default_title(Kind::Video, &source)),
            source,
            edited: false,
            media: MediaRef {
                file: VIDEO_FILE.to_owned(),
                bytes: 0,
            },
            document: None,
            edited_media: None,
            state: Some(VideoState::Recording),
            duration_ms: None,
            recovered: false,
            tracks: None,
            markers: None,
            poster: None,
            edited_unix_ms: None,
            exported: None,
            slides: None,
            scenes: None,
            extra: serde_json::Map::new(),
        };
        fs::create_dir_all(&self.library_dir)
            .map_err(|e| LibraryError::io(&self.library_dir, e))?;
        let temp = self.library_dir.join(format!("{TEMP_PREFIX}{id}"));
        let bundle = bundle_path(&self.library_dir, &id);
        let assembled = fs::create_dir(&temp)
            .map_err(|e| LibraryError::io(&temp, e))
            .and_then(|()| manifest.write(&temp))
            .and_then(|()| fs::rename(&temp, &bundle).map_err(|e| LibraryError::io(&bundle, e)));
        if let Err(e) = assembled {
            let _ = fs::remove_dir_all(&temp);
            return Err(e);
        }
        let row = Row::from_manifest(&manifest);
        let stamp = manifest_stamp(&bundle).unwrap_or((0, 0));
        if let Err(e) = self.with_index(|index| index.upsert(&row, stamp)) {
            log::error!("recording {id} started but not indexed: {e}");
        }
        Ok((self.item(row), bundle))
    }

    /// Finishes a recording that stopped normally: state `finished`, the
    /// duration, tracks and markers recorded, `poster.png` written and the
    /// thumbnail made from it in the background (as for stills). Fails if
    /// the item is not a recording in progress or `recording.mp4` is
    /// missing.
    pub fn finish_video(&self, id: &str, meta: VideoMeta) -> Result<Item, LibraryError> {
        self.complete_video(id, meta, VideoState::Finished)
    }

    /// Finishes a recording cut off by a crash, after the caller has
    /// recovered its media: state `recovered` and `recovered: true` until
    /// [`Library::ack_recovered`]. A bundle with nothing decodable is
    /// kept, with `duration_ms: 0`; if `recording.mp4` is missing an empty
    /// one is put in its place so the item stays listable and deletable.
    pub fn mark_recovered(&self, id: &str, meta: VideoMeta) -> Result<Item, LibraryError> {
        self.complete_video(id, meta, VideoState::Recovered)
    }

    fn complete_video(
        &self,
        id: &str,
        meta: VideoMeta,
        state: VideoState,
    ) -> Result<Item, LibraryError> {
        let VideoMeta {
            duration_ms,
            tracks,
            markers,
            poster,
            size_px,
        } = meta;
        if let Some((w, h)) = size_px
            && (w == 0 || h == 0)
        {
            return Err(LibraryError::Invalid("zero-sized video".into()));
        }
        let poster_png = match &poster {
            Some(image) => {
                image.as_ref().validate()?;
                Some(encode(image.as_ref(), Format::Png, 0)?)
            }
            None => None,
        };
        let item = self.update_manifest(id, |bundle, manifest| {
            if !manifest.is_recording() {
                return Err(LibraryError::Invalid(format!(
                    "{id} is not a recording in progress"
                )));
            }
            let media = bundle.join(VIDEO_FILE);
            let bytes = match fs::metadata(&media) {
                Ok(meta) if meta.is_file() => meta.len(),
                Ok(_) => return Err(LibraryError::Invalid(format!("{VIDEO_FILE} is not a file"))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if state == VideoState::Finished {
                        return Err(LibraryError::Invalid(format!("{id} has no {VIDEO_FILE}")));
                    }
                    fs::write(&media, []).map_err(|e| LibraryError::io(&media, e))?;
                    0
                }
                Err(e) => return Err(LibraryError::io(&media, e)),
            };
            if let Some(png) = &poster_png {
                write_in_bundle(bundle, POSTER_FILE, png)?;
                manifest.poster = Some(POSTER_FILE.to_owned());
            }
            if let Some((w, h)) = size_px {
                manifest.width_px = w;
                manifest.height_px = h;
            }
            manifest.media = MediaRef {
                file: VIDEO_FILE.to_owned(),
                bytes,
            };
            manifest.state = Some(state);
            manifest.recovered = state == VideoState::Recovered;
            manifest.duration_ms = Some(duration_ms);
            manifest.tracks = Some(tracks);
            manifest.markers = Some(markers);
            Ok(())
        })?;
        if let Some(image) = poster {
            self.thumbs
                .queue(item.id.clone(), item.bundle_path.clone(), Some(image));
        }
        Ok(item)
    }

    /// Clears the `recovered` flag once the user has seen the recovered
    /// recording. The state stays `recovered`.
    pub fn ack_recovered(&self, id: &str) -> Result<Item, LibraryError> {
        self.update_manifest(id, |_, manifest| {
            manifest.recovered = false;
            Ok(())
        })
    }

    /// Bundles still in state `recording`, oldest first: recordings cut off
    /// by a crash, for recovery at start-up. Read from the bundles, not the
    /// index. Call before starting a new recording, or filter out its id.
    pub fn unfinished(&self) -> Result<Vec<(String, PathBuf)>, LibraryError> {
        let entries = match fs::read_dir(&self.library_dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(LibraryError::io(&self.library_dir, e)),
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(id_from_bundle_name) else {
                continue;
            };
            let bundle = entry.path();
            match Manifest::read(&bundle) {
                Ok(manifest) if manifest.is_recording() => found.push((id.to_owned(), bundle)),
                Ok(_) => {}
                Err(e) => log::warn!("not a recoverable bundle: {e}"),
            }
        }
        found.sort();
        Ok(found)
    }

    /// Removes a capture from disk at once, never to the Trash, whatever
    /// the library's [`DeleteMode`]: for a recording the user discarded.
    pub fn discard(&self, id: &str) -> Result<(), LibraryError> {
        if !is_valid_id(id) {
            return Err(LibraryError::InvalidId(id.to_owned()));
        }
        let bundle = bundle_path(&self.library_dir, id);
        let indexed = self.with_index(|index| index.remove(id))?;
        if !bundle.exists() {
            return if indexed {
                Ok(())
            } else {
                Err(LibraryError::NotFound(id.to_owned()))
            };
        }
        self.dispose(&bundle, DeleteMode::Unlink).map(|_| ())
    }

    /// One page of captures, newest first, with the total match count.
    ///
    /// Rows whose bundle or media has vanished since the last sync are
    /// dropped from the index on the way and never returned.
    pub fn list(&self, query: &Query) -> Result<Page, LibraryError> {
        // Each pass that finds vanished bundles forgets them and asks again.
        for _ in 0..4 {
            let (rows, total) = self.with_index(|index| index.list(query))?;
            let items: Vec<Item> = rows.into_iter().map(|row| self.item(row)).collect();
            let gone: Vec<&Item> = items
                .iter()
                .filter(|item| !Self::is_present(item))
                .collect();
            if gone.is_empty() {
                return Ok(Page { items, total });
            }
            for item in gone {
                self.with_index(|index| index.remove(&item.id))?;
            }
        }
        // The directory is changing under us faster than we can look.
        self.sync()?;
        let (rows, total) = self.with_index(|index| index.list(query))?;
        Ok(Page {
            items: rows.into_iter().map(|row| self.item(row)).collect(),
            total,
        })
    }

    /// One capture by id.
    pub fn get(&self, id: &str) -> Result<Item, LibraryError> {
        if !is_valid_id(id) {
            return Err(LibraryError::InvalidId(id.to_owned()));
        }
        if let Some(row) = self.with_index(|index| index.get(id))? {
            let item = self.item(row);
            if Self::is_present(&item) {
                return Ok(item);
            }
            self.with_index(|index| index.remove(id))?;
            return Err(LibraryError::NotFound(id.to_owned()));
        }
        // Not indexed: it may have been put there behind our back.
        let bundle = bundle_path(&self.library_dir, id);
        if !bundle.is_dir() {
            return Err(LibraryError::NotFound(id.to_owned()));
        }
        let manifest = Manifest::read(&bundle)?;
        let row = Row::from_manifest(&manifest);
        let stamp = manifest_stamp(&bundle).unwrap_or((0, 0));
        self.with_index(|index| index.upsert(&row, stamp))?;
        Ok(self.item(row))
    }

    /// Removes a capture: its bundle goes to the Trash (or is unlinked, per
    /// [`DeleteMode`]) and its row leaves the index. Says which happened:
    /// on a volume with no Trash the bundle is unlinked even in
    /// [`DeleteMode::Trash`], as Finder's "delete immediately" would.
    pub fn delete(&self, id: &str) -> Result<Disposal, LibraryError> {
        if !is_valid_id(id) {
            return Err(LibraryError::InvalidId(id.to_owned()));
        }
        let bundle = bundle_path(&self.library_dir, id);
        let indexed = self.with_index(|index| index.remove(id))?;
        if !bundle.exists() {
            // Already gone from disk; forgetting the row was all there was
            // left to do.
            return if indexed {
                Ok(Disposal::Unlinked)
            } else {
                Err(LibraryError::NotFound(id.to_owned()))
            };
        }
        self.dispose(&bundle, self.delete_mode)
    }

    fn dispose(&self, bundle: &Path, mode: DeleteMode) -> Result<Disposal, LibraryError> {
        if mode == DeleteMode::Trash {
            match move_to_trash(bundle) {
                Ok(()) => return Ok(Disposal::Trashed),
                // A volume without a Trash (some network and external
                // volumes): removing is what Finder offers there too.
                Err(e) => log::warn!("{}: cannot move to Trash ({e}); removing", bundle.display()),
            }
        }
        // Rename first so the bundle leaves the list in one step even if
        // removing its files is interrupted.
        let name = bundle
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let doomed = self
            .library_dir
            .join(format!("{TEMP_PREFIX}deleted-{name}"));
        let target = if fs::rename(bundle, &doomed).is_ok() {
            doomed.as_path()
        } else {
            bundle
        };
        // The thumbnail thread may be writing into the bundle at this very
        // moment, which makes one removal pass miss a file; go again.
        let mut result = fs::remove_dir_all(target);
        for _ in 0..3 {
            match &result {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(5));
                    result = fs::remove_dir_all(target);
                }
                _ => break,
            }
        }
        match result {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(LibraryError::io(bundle, e)),
            _ => Ok(Disposal::Unlinked),
        }
    }

    /// Reads a bundle's manifest, lets `change` alter it, writes it back if
    /// it differs and brings the index in line. One change at a time.
    fn update_manifest(
        &self,
        id: &str,
        change: impl FnOnce(&Path, &mut Manifest) -> Result<(), LibraryError>,
    ) -> Result<Item, LibraryError> {
        let item = self.get(id)?;
        let _one_at_a_time = self
            .manifests
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let before = Manifest::read(&item.bundle_path)?;
        let mut manifest = before.clone();
        change(&item.bundle_path, &mut manifest)?;
        if manifest != before {
            manifest.write(&item.bundle_path)?;
        }
        let row = Row::from_manifest(&manifest);
        let stamp = manifest_stamp(&item.bundle_path).unwrap_or((0, 0));
        self.with_index(|index| index.upsert(&row, stamp))?;
        Ok(self.item(row))
    }

    /// Marks a capture as edited (or not) in its manifest and the index.
    /// Edited captures are never pruned.
    pub fn mark_edited(&self, id: &str, edited: bool) -> Result<Item, LibraryError> {
        self.update_manifest(id, |_, manifest| {
            manifest.edited = edited;
            Ok(())
        })
    }

    /// The capture's annotation document as saved (JSON text), or `None`
    /// when it has never been edited. The library does not look inside.
    pub fn document(&self, id: &str) -> Result<Option<String>, LibraryError> {
        let item = self.get(id)?;
        let path = item.bundle_path.join(DOCUMENT_FILE);
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(LibraryError::io(path, e)),
        }
    }

    /// Saves the capture's annotation document (`document.json`, written
    /// whole or not at all) and records whether the capture now counts as
    /// edited: pass `false` for a document with nothing in it, and the time
    /// (`edited_unix_ms`, now). The edited picture and the thumbnail are not
    /// touched; see
    /// [`Library::set_edited_image`].
    pub fn save_document(&self, id: &str, json: &str, edited: bool) -> Result<Item, LibraryError> {
        self.update_manifest(id, |bundle, manifest| {
            write_in_bundle(bundle, DOCUMENT_FILE, json.as_bytes())?;
            manifest.document = Some(DOCUMENT_FILE.to_owned());
            manifest.edited = edited;
            manifest.edited_unix_ms = Some(now_unix_ms());
            Ok(())
        })
    }

    /// A recording's video document as saved (`project.json`), or `None`
    /// when it has never been edited. The library does not look inside.
    pub fn project(&self, id: &str) -> Result<Option<String>, LibraryError> {
        let item = self.get(id)?;
        let path = item.bundle_path.join(PROJECT_FILE);
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(LibraryError::io(path, e)),
        }
    }

    /// Saves a recording's video document (`project.json`, whole or not at
    /// all), whether it counts as edited, and when it changed
    /// (`edited_unix_ms`). `recording.mp4` is never touched.
    pub fn save_project(
        &self,
        id: &str,
        json: &str,
        edited: bool,
        changed_unix_ms: i64,
    ) -> Result<Item, LibraryError> {
        self.update_manifest(id, |bundle, manifest| {
            if manifest.kind == Kind::Still {
                return Err(LibraryError::Invalid(format!("{id} is not a video")));
            }
            write_in_bundle(bundle, PROJECT_FILE, json.as_bytes())?;
            if manifest.media.file == PROJECT_FILE {
                // A storyboard's project is its media.
                manifest.media.bytes = json.len() as u64;
            }
            manifest.document = Some(PROJECT_FILE.to_owned());
            manifest.edited = edited;
            manifest.edited_unix_ms = Some(changed_unix_ms);
            Ok(())
        })
    }

    /// Replaces a recording's poster (`poster.png`) with a frame of the
    /// edited timeline and makes the thumbnail from it, both before this
    /// returns. The media stays `recording.mp4`.
    pub fn set_video_poster(
        &self,
        id: &str,
        png: &[u8],
        pixels: ImageRef<'_>,
    ) -> Result<Item, LibraryError> {
        pixels.validate()?;
        self.thumbs.wait_idle();
        let item = self.update_manifest(id, |bundle, manifest| {
            if manifest.kind == Kind::Still {
                return Err(LibraryError::Invalid(format!("{id} is not a video")));
            }
            write_in_bundle(bundle, POSTER_FILE, png)?;
            manifest.poster = Some(POSTER_FILE.to_owned());
            Ok(())
        })?;
        write_thumb(&item.bundle_path, Some(pixels))?;
        Ok(self.item_refreshed(item))
    }

    /// Records the latest export of an edited video: an absolute path
    /// outside the bundle and when it finished.
    pub fn set_exported(&self, id: &str, path: &Path, unix_ms: i64) -> Result<Item, LibraryError> {
        self.update_manifest(id, |_, manifest| {
            manifest.exported = Some(ExportedRef {
                path: path.to_string_lossy().into_owned(),
                unix_ms,
            });
            Ok(())
        })
    }

    /// Stores the edited picture of a capture (`edited.png`) and makes the
    /// thumbnail from it, both before this returns. The capture is marked
    /// edited; its item's `media_path`, `width_px` and `height_px` describe
    /// the edited picture from now on. `png` is the encoding of `pixels`.
    pub fn set_edited_image(
        &self,
        id: &str,
        png: &[u8],
        pixels: ImageRef<'_>,
    ) -> Result<Item, LibraryError> {
        pixels.validate()?;
        // A thumbnail still queued for this bundle must not land after ours.
        self.thumbs.wait_idle();
        let item = self.update_manifest(id, |bundle, manifest| {
            write_in_bundle(bundle, EDITED_FILE, png)?;
            manifest.edited = true;
            manifest.edited_media = Some(EditedRef {
                file: EDITED_FILE.to_owned(),
                bytes: png.len() as u64,
                width_px: pixels.width_px,
                height_px: pixels.height_px,
            });
            Ok(())
        })?;
        write_thumb(&item.bundle_path, Some(pixels))?;
        Ok(self.item_refreshed(item))
    }

    /// Returns a capture to its unedited state: the document and the edited
    /// picture are removed, the thumbnail is made again from the source, and
    /// the item's `media_path` is the source media again. Does nothing to a
    /// capture that has no edits.
    pub fn clear_edits(&self, id: &str) -> Result<Item, LibraryError> {
        self.thumbs.wait_idle();
        let mut had_picture = false;
        let item = self.update_manifest(id, |bundle, manifest| {
            had_picture = manifest.edited_media.is_some();
            manifest.edited = false;
            manifest.edited_media = None;
            manifest.document = None;
            manifest.edited_unix_ms = None;
            for name in [DOCUMENT_FILE, EDITED_FILE] {
                match fs::remove_file(bundle.join(name)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(LibraryError::io(bundle.join(name), e));
                    }
                    _ => {}
                }
            }
            Ok(())
        })?;
        if had_picture || !item.thumb_ready {
            // The thumbnail showed the edited picture.
            write_thumb(&item.bundle_path, None)?;
        }
        Ok(self.item_refreshed(item))
    }

    /// `item` with `thumb_ready` looked at again.
    fn item_refreshed(&self, mut item: Item) -> Item {
        item.thumb_ready = item.thumb_path.is_file();
        item
    }

    /// Removes unedited captures older than `retention_days` and returns
    /// their ids. `0` means keep forever and removes nothing.
    pub fn prune(&self, retention_days: u32) -> Result<Vec<String>, LibraryError> {
        self.prune_at(retention_days, now_unix_ms())
    }

    /// [`Library::prune`] against a given clock.
    ///
    /// The index only nominates candidates. Each one's manifest is read
    /// again just before removal, so a capture that was edited (or whose
    /// manifest cannot be read) is kept whatever the index believed.
    pub fn prune_at(
        &self,
        retention_days: u32,
        now_unix_ms: i64,
    ) -> Result<Vec<String>, LibraryError> {
        if retention_days == 0 {
            return Ok(Vec::new());
        }
        let cutoff = now_unix_ms.saturating_sub(i64::from(retention_days) * 86_400_000);
        self.sync()?;
        let candidates = self.with_index(|index| index.prunable(cutoff))?;
        let mut removed = Vec::new();
        for id in candidates {
            let bundle = bundle_path(&self.library_dir, &id);
            match Manifest::read(&bundle) {
                Ok(manifest)
                    if !manifest.edited
                        && !manifest.is_recording()
                        && manifest.kind != Kind::Storyboard
                        && manifest.kind != Kind::Show
                        && manifest.created_unix_ms < cutoff => {}
                Ok(_) => continue,
                Err(e) => {
                    log::warn!("not pruning {id}: {e}");
                    continue;
                }
            }
            match self.delete(&id) {
                Ok(_) => removed.push(id),
                Err(e) => log::warn!("pruning {id} failed: {e}"),
            }
        }
        Ok(removed)
    }

    /// Reconciles the index with the bundles on disk: indexes new bundles,
    /// re-reads changed manifests, forgets bundles that are gone or have
    /// become invalid (manifest unreadable, media missing or truncated).
    /// Cost is one directory listing and two `stat`s per bundle; only new
    /// and changed manifests are read.
    pub fn sync(&self) -> Result<SyncReport, LibraryError> {
        let mut index = self.lock_index();
        match self.sync_locked(&mut index) {
            Err(LibraryError::Index(e)) if is_corruption(&e) => {
                log::warn!("index corrupt ({e}); rebuilding from the bundles");
                *index = Index::recreate(&self.index_path, &self.library_dir)?;
                self.sync_locked(&mut index)
            }
            other => other,
        }
    }

    /// Throws the index away and builds it again from the bundles.
    pub fn rebuild(&self) -> Result<SyncReport, LibraryError> {
        let report = {
            let mut index = self.lock_index();
            *index = Index::recreate(&self.index_path, &self.library_dir)?;
            self.sync_locked(&mut index)?
        };
        self.queue_missing_thumbnails();
        Ok(report)
    }

    fn sync_locked(&self, index: &mut Index) -> Result<SyncReport, LibraryError> {
        let mut report = SyncReport::default();
        let known = index.stamps()?;
        let mut on_disk: HashSet<String> = HashSet::new();
        let mut upserts: Vec<(Row, (i64, i64), bool)> = Vec::new();
        let entries = match fs::read_dir(&self.library_dir) {
            Ok(entries) => entries,
            // No directory is an empty library, not an error: the user may
            // have removed the whole folder.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir_all(&self.library_dir)
                    .and_then(|()| fs::read_dir(&self.library_dir))
                    .map_err(|e| LibraryError::io(&self.library_dir, e))?
            }
            Err(e) => return Err(LibraryError::io(&self.library_dir, e)),
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(id_from_bundle_name) else {
                continue;
            };
            let bundle = entry.path();
            if !bundle.is_dir() {
                continue;
            }
            let stamp = manifest_stamp(&bundle);
            if let (Some(stamp), Some(indexed)) = (stamp, known.get(id)) {
                // Unchanged if the manifest is the one indexed and the media
                // it names is still there at full size.
                // A recording's media grows; only its manifest matters.
                let media_intact = indexed.state == Some(VideoState::Recording)
                    || fs::metadata(bundle.join(&indexed.media_file))
                        .is_ok_and(|meta| meta.is_file() && meta.len() == indexed.bytes);
                if stamp == indexed.stamp && media_intact {
                    on_disk.insert(id.to_owned());
                    continue;
                }
            }
            match Manifest::read(&bundle) {
                Ok(manifest) => {
                    on_disk.insert(id.to_owned());
                    let is_new = !known.contains_key(id);
                    upserts.push((
                        Row::from_manifest(&manifest),
                        stamp.unwrap_or((0, 0)),
                        is_new,
                    ));
                }
                Err(e) => {
                    log::warn!("skipping damaged bundle: {e}");
                    report.damaged.push(bundle);
                }
            }
        }
        let gone: Vec<&String> = known.keys().filter(|id| !on_disk.contains(*id)).collect();
        if !upserts.is_empty() || !gone.is_empty() {
            index.transaction(|index| {
                for (row, stamp, _) in &upserts {
                    index.upsert(row, *stamp)?;
                }
                for id in &gone {
                    index.remove(id)?;
                }
                Ok(())
            })?;
        }
        for (row, _, is_new) in upserts {
            if is_new {
                report.added.push(row.id);
            } else {
                report.updated.push(row.id);
            }
        }
        report.removed = gone.into_iter().cloned().collect();
        report.added.sort();
        report.updated.sort();
        report.removed.sort();
        report.damaged.sort();
        report.total = index.count()?;
        Ok(report)
    }

    /// Queues a thumbnail for every indexed capture that lacks one and has
    /// a picture to make it from (a still, or a video's poster).
    fn queue_missing_thumbnails(&self) {
        let Ok(stamps) = self.with_index(|index| index.stamps()) else {
            return;
        };
        let mut ids: Vec<String> = stamps.into_keys().collect();
        ids.sort_by(|a, b| b.cmp(a)); // newest first: those are looked at first
        for id in ids {
            let bundle = bundle_path(&self.library_dir, &id);
            let has_picture =
                bundle.join(STILL_FILE).is_file() || bundle.join(POSTER_FILE).is_file();
            if has_picture && !bundle.join(THUMB_FILE).is_file() {
                self.thumbs.queue(id, bundle, None);
            }
        }
    }

    /// Blocks until every queued thumbnail is written (or has failed) and
    /// its event delivered. For tests and command-line use.
    pub fn wait_for_thumbnails(&self) {
        self.thumbs.wait_idle();
    }

    fn remove_stale_temp_dirs(&self) {
        let Ok(entries) = fs::read_dir(&self.library_dir) else {
            return;
        };
        for entry in entries.flatten() {
            if !entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
                continue;
            }
            let age = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok());
            // Young ones may belong to another process mid-capture.
            if age.is_some_and(|age| age >= STALE_TEMP) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Moves a path to the user's Trash through `NSFileManager`, which needs no
/// permission and shows no prompt (the alternative, scripting Finder, asks
/// for Automation access).
fn move_to_trash(path: &Path) -> Result<(), trash::Error> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    let mut context = trash::TrashContext::new();
    context.set_delete_method(DeleteMethod::NsFileManager);
    context.delete(path)
}
