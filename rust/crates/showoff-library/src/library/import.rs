//! M4: imported stills and videos, and storyboards (`WAVE_20261201002821.md`
//! decisions 1 and 2).
//!
//! ```text
//! <id>.showoff/            an imported image
//!   capture.png            decoded, sRGB (what a captured still holds)
//!   original.<ext>         the file as imported
//!
//! <id>.showoff/            an imported video
//!   recording.<ext>        the file as imported, never re-encoded
//!   poster.png
//!
//! <id>.showoff/            a storyboard
//!   project.json           the video document; the manifest's media
//!   media/<hash>.<ext>     every slide's file, copied once by content
//!   media/voice-<n>.m4a    voiceover and narration takes
//!   poster.png             its first slide
//! ```

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use crate::error::LibraryError;
use crate::index::Row;
use crate::manifest::{
    MANIFEST_VERSION, Manifest, MediaRef, POSTER_FILE, PROJECT_FILE, bundle_path, manifest_stamp,
    write_in_bundle,
};
use crate::types::{Item, Kind, Source, Tracks, VideoState};
use showoff_dest::{Format, Image, encode};

use super::{Library, TEMP_PREFIX, default_title, now_unix_ms};

/// The directory inside a storyboard bundle that holds the slides' files.
pub const MEDIA_DIR: &str = "media";
/// The stem of an imported image's original file (`original.<ext>`).
pub const ORIGINAL_STEM: &str = "original";
/// The stem of an imported video's file (`recording.<ext>`).
pub const IMPORTED_VIDEO_STEM: &str = "recording";

/// Bytes copied between progress reports.
const COPY_CHUNK: usize = 8 << 20;

/// An imported video, as probed by the caller.
#[derive(Clone, Debug)]
pub struct ImportVideo {
    /// Video width in pixels.
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// Length in ms.
    pub duration_ms: u64,
    /// Audio tracks (`system_audio` = it has sound); never an input track.
    pub tracks: Tracks,
    /// A frame for the poster and the thumbnail.
    pub poster: Option<Image>,
    /// Title; the file's name when absent.
    pub title: Option<String>,
    /// Kind `import`, with `original_name`.
    pub source: Source,
    /// Import time; now when absent.
    pub created_unix_ms: Option<i64>,
}

/// A storyboard about to be made.
#[derive(Clone, Debug)]
pub struct NewStoryboard {
    /// Title; "Storyboard" when absent.
    pub title: Option<String>,
    /// Creation time; now when absent.
    pub created_unix_ms: Option<i64>,
}

/// What [`Library::create_storyboard`]'s `fill` puts in the new bundle.
#[derive(Clone, Debug)]
pub struct StoryboardContent {
    /// The video document's JSON (`project.json`).
    pub project_json: String,
    /// The output size.
    pub width_px: u32,
    /// The output size.
    pub height_px: u32,
    /// Its length in ms.
    pub duration_ms: u64,
    /// How many slides.
    pub slides: u32,
    /// The first slide, for the poster and the thumbnail.
    pub poster: Option<Image>,
}

/// A file's extension, lower case, or `fallback`.
fn extension_of(file: &Path, fallback: &str) -> String {
    file.extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.len() <= 8 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| fallback.to_owned())
}

/// Copy `from` to `to` in chunks, reporting `(bytes_done, bytes_total)`
/// after each.
fn copy_with_progress(
    from: &Path,
    to: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64, LibraryError> {
    let mut input = fs::File::open(from).map_err(|e| LibraryError::io(from, e))?;
    let total = input
        .metadata()
        .map_err(|e| LibraryError::io(from, e))?
        .len();
    let mut output = fs::File::create(to).map_err(|e| LibraryError::io(to, e))?;
    let mut buffer = vec![0u8; COPY_CHUNK.min(usize::try_from(total).unwrap_or(COPY_CHUNK).max(1))];
    let mut done = 0u64;
    progress(0, total);
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|e| LibraryError::io(from, e))?;
        if read == 0 {
            break;
        }
        output
            .write_all(&buffer[..read])
            .map_err(|e| LibraryError::io(to, e))?;
        done += read as u64;
        progress(done, total);
    }
    output.sync_all().map_err(|e| LibraryError::io(to, e))?;
    Ok(done)
}

/// A 64-bit content hash of a file (words mixed as in SplitMix64, plus the
/// length). Stable across builds: it names files in storyboard bundles.
pub fn content_hash(file: &Path) -> Result<u64, LibraryError> {
    let mut input = fs::File::open(file).map_err(|e| LibraryError::io(file, e))?;
    let mut buffer = vec![0u8; 1 << 20];
    let mut hash: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut length: u64 = 0;
    let mut carry: Vec<u8> = Vec::with_capacity(8);
    let mix = |hash: u64, word: u64| {
        let mut z = (hash ^ word).wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|e| LibraryError::io(file, e))?;
        if read == 0 {
            break;
        }
        length += read as u64;
        let mut bytes = &buffer[..read];
        if !carry.is_empty() {
            let need = 8 - carry.len();
            let take = need.min(bytes.len());
            carry.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if carry.len() == 8 {
                let mut word = [0u8; 8];
                word.copy_from_slice(&carry);
                hash = mix(hash, u64::from_le_bytes(word));
                carry.clear();
            }
        }
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            hash = mix(hash, u64::from_le_bytes(*word));
        }
        carry.extend_from_slice(rest);
    }
    let mut tail = [0u8; 8];
    tail[..carry.len()].copy_from_slice(&carry);
    hash = mix(hash, u64::from_le_bytes(tail));
    Ok(mix(hash, length))
}

/// Copy `file` into the storyboard bundle's `media/` as `<hash>.<ext>`,
/// unless a file with that content is already there, and return its path
/// relative to the bundle (`media/…`).
pub fn copy_media(bundle: &Path, file: &Path) -> Result<String, LibraryError> {
    let hash = content_hash(file)?;
    let name = format!("{hash:016x}.{}", extension_of(file, "bin"));
    let dir = bundle.join(MEDIA_DIR);
    fs::create_dir_all(&dir).map_err(|e| LibraryError::io(&dir, e))?;
    let target = dir.join(&name);
    let size = fs::metadata(file)
        .map_err(|e| LibraryError::io(file, e))?
        .len();
    let present = fs::metadata(&target).is_ok_and(|m| m.is_file() && m.len() == size);
    if !present {
        let temp = dir.join(format!(".{name}.tmp"));
        // `fs::copy` clones on APFS: instant and no extra space.
        fs::copy(file, &temp)
            .and_then(|_| fs::rename(&temp, &target))
            .map_err(|e| {
                let _ = fs::remove_file(&temp);
                LibraryError::io(&target, e)
            })?;
    }
    Ok(format!("{MEDIA_DIR}/{name}"))
}

impl Library {
    /// Assemble a bundle in a temporary directory with `fill`, write
    /// `manifest`, rename it into place and index it.
    pub(super) fn assemble(
        &self,
        manifest: &mut Manifest,
        fill: impl FnOnce(&Path, &mut Manifest) -> Result<(), LibraryError>,
    ) -> Result<(Row, std::path::PathBuf), LibraryError> {
        fs::create_dir_all(&self.library_dir)
            .map_err(|e| LibraryError::io(&self.library_dir, e))?;
        let temp = self
            .library_dir
            .join(format!("{TEMP_PREFIX}{}", manifest.id));
        let bundle = bundle_path(&self.library_dir, &manifest.id);
        let assembled = fs::create_dir(&temp)
            .map_err(|e| LibraryError::io(&temp, e))
            .and_then(|()| fill(&temp, manifest))
            .and_then(|()| manifest.write(&temp))
            .and_then(|()| fs::rename(&temp, &bundle).map_err(|e| LibraryError::io(&bundle, e)));
        if let Err(e) = assembled {
            let _ = fs::remove_dir_all(&temp);
            return Err(e);
        }
        let row = Row::from_manifest(manifest);
        let stamp = manifest_stamp(&bundle).unwrap_or((0, 0));
        if let Err(e) = self.with_index(|index| index.upsert(&row, stamp)) {
            log::error!("{} saved but not indexed: {e}", manifest.id);
        }
        Ok((row, bundle))
    }

    /// A manifest for a new item of `kind`.
    pub(super) fn new_manifest(
        &self,
        kind: Kind,
        source: Source,
        title: Option<String>,
        created_unix_ms: Option<i64>,
        size: (u32, u32),
    ) -> Manifest {
        let created_unix_ms = created_unix_ms.unwrap_or_else(now_unix_ms);
        let id = self.new_id(created_unix_ms);
        Manifest {
            version: MANIFEST_VERSION,
            id,
            kind,
            created_unix_ms,
            width_px: size.0,
            height_px: size.1,
            scale: 1.0,
            title: title
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| default_title(kind, &source)),
            source,
            edited: false,
            media: MediaRef {
                file: String::new(),
                bytes: 0,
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
        }
    }

    /// Import a video file (decision 1): copied unchanged as
    /// `recording.<ext>` with progress, a finished video item with no input
    /// track; the poster and thumbnail come from `video.poster`.
    pub fn import_video(
        &self,
        file: &Path,
        video: ImportVideo,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Item, LibraryError> {
        if video.width_px == 0 || video.height_px == 0 {
            return Err(LibraryError::Invalid("zero-sized video".into()));
        }
        let title = video.title.clone().or_else(|| file_stem(file));
        let mut manifest = self.new_manifest(
            Kind::Video,
            video.source.clone(),
            title,
            video.created_unix_ms,
            (video.width_px, video.height_px),
        );
        let poster_png = match &video.poster {
            Some(image) => {
                image.as_ref().validate()?;
                Some(encode(image.as_ref(), Format::Png, 0)?)
            }
            None => None,
        };
        let name = format!("{IMPORTED_VIDEO_STEM}.{}", extension_of(file, "mp4"));
        let (row, bundle) = self.assemble(&mut manifest, |temp, manifest| {
            let bytes = copy_with_progress(file, &temp.join(&name), progress)?;
            if let Some(png) = &poster_png {
                write_in_bundle(temp, POSTER_FILE, png)?;
                manifest.poster = Some(POSTER_FILE.to_owned());
            }
            manifest.media = MediaRef {
                file: name.clone(),
                bytes,
            };
            manifest.state = Some(VideoState::Finished);
            manifest.duration_ms = Some(video.duration_ms);
            manifest.tracks = Some(Tracks {
                input: false,
                ..video.tracks
            });
            manifest.markers = Some(Vec::new());
            Ok(())
        })?;
        if let Some(image) = video.poster {
            self.thumbs.queue(row.id.clone(), bundle, Some(image));
        }
        Ok(self.item(row))
    }

    /// Make a storyboard (decision 2): `fill` copies the slides' files into
    /// the new bundle (with [`copy_media`]) and returns the document; the
    /// bundle appears whole or not at all. The poster and thumbnail are
    /// `content.poster`.
    pub fn create_storyboard(
        &self,
        new: NewStoryboard,
        fill: impl FnOnce(&Path) -> Result<StoryboardContent, LibraryError>,
    ) -> Result<Item, LibraryError> {
        let mut manifest = self.new_manifest(
            Kind::Storyboard,
            Source::new(crate::types::SourceKind::Import),
            new.title,
            new.created_unix_ms,
            (1, 1),
        );
        let mut poster = None;
        let (row, bundle) = self.assemble(&mut manifest, |temp, manifest| {
            let content = fill(temp)?;
            if content.width_px == 0 || content.height_px == 0 {
                return Err(LibraryError::Invalid("zero-sized storyboard".into()));
            }
            write_in_bundle(temp, PROJECT_FILE, content.project_json.as_bytes())?;
            if let Some(image) = &content.poster {
                image.as_ref().validate()?;
                let png = encode(image.as_ref(), Format::Png, 0)?;
                write_in_bundle(temp, POSTER_FILE, &png)?;
                manifest.poster = Some(POSTER_FILE.to_owned());
            }
            manifest.width_px = content.width_px;
            manifest.height_px = content.height_px;
            manifest.media = MediaRef {
                file: PROJECT_FILE.to_owned(),
                bytes: content.project_json.len() as u64,
            };
            manifest.document = Some(PROJECT_FILE.to_owned());
            manifest.duration_ms = Some(content.duration_ms);
            manifest.slides = Some(content.slides);
            poster = content.poster;
            Ok(())
        })?;
        if let Some(image) = poster {
            self.thumbs.queue(row.id.clone(), bundle, Some(image));
        }
        Ok(self.item(row))
    }

    /// A storyboard's length and slide count changed (on every project save).
    pub fn set_storyboard_info(
        &self,
        id: &str,
        duration_ms: u64,
        slides: u32,
        size: (u32, u32),
    ) -> Result<Item, LibraryError> {
        self.update_manifest(id, |_, manifest| {
            if manifest.kind != Kind::Storyboard {
                return Err(LibraryError::Invalid(format!("{id} is not a storyboard")));
            }
            manifest.duration_ms = Some(duration_ms);
            manifest.slides = Some(slides);
            if size.0 > 0 && size.1 > 0 {
                manifest.width_px = size.0;
                manifest.height_px = size.1;
            }
            Ok(())
        })
    }
}

/// An imported image's original, copied beside `capture.png` while its
/// bundle is assembled (`original.<ext>`).
pub(crate) fn copy_original(temp: &Path, original: &Path) -> Result<(), LibraryError> {
    let name = format!("{ORIGINAL_STEM}.{}", extension_of(original, "img"));
    let target = temp.join(name);
    fs::copy(original, &target)
        .map(|_| ())
        .map_err(|e| LibraryError::io(&target, e))
}

fn file_stem(file: &Path) -> Option<String> {
    file.file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .filter(|s| !s.trim().is_empty())
}
