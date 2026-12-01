//! M5: shows (`WAVE_20261201054417.md` decision 1).
//!
//! ```text
//! <id>.showoff/            a show
//!   show.json              the plan; the manifest's media
//!   media/<hash>.<ext>     every slide and clip scene's file, copied once
//!   poster.png             its first scene, then the edited result
//!   project.json           once recorded: the video document (kind "show")
//!   sources/<n>/           once recorded: recording.mp4 and input.soit of
//!                          one live source
//!   show.log               the switch log of the latest take, JSON lines
//! ```

use std::path::Path;

use crate::error::LibraryError;
use crate::manifest::{MediaRef, POSTER_FILE, PROJECT_FILE, SHOW_FILE, write_in_bundle};
use crate::types::{Item, Kind, Source};
use showoff_dest::{Format, Image, encode};

use super::Library;

/// A show about to be made.
#[derive(Clone, Debug)]
pub struct NewShow {
    /// Title; "Show" when absent.
    pub title: Option<String>,
    /// Creation time; now when absent.
    pub created_unix_ms: Option<i64>,
}

/// What [`Library::create_show`]'s `fill` puts in the new bundle.
#[derive(Clone, Debug)]
pub struct ShowContent {
    /// The plan's JSON (`show.json`).
    pub plan_json: String,
    /// The output size.
    pub width_px: u32,
    /// The output size.
    pub height_px: u32,
    /// How many scenes.
    pub scenes: u32,
    /// The first scene's picture, for the poster and the thumbnail.
    pub poster: Option<Image>,
}

impl Library {
    /// Make a show: `fill` copies the scenes' files into the new bundle
    /// (with [`super::import::copy_media`]) and returns the plan; the bundle
    /// appears whole or not at all.
    pub fn create_show(
        &self,
        new: NewShow,
        fill: impl FnOnce(&Path) -> Result<ShowContent, LibraryError>,
    ) -> Result<Item, LibraryError> {
        let mut manifest = self.new_manifest(
            Kind::Show,
            Source::new(crate::types::SourceKind::Import),
            new.title,
            new.created_unix_ms,
            (1, 1),
        );
        let mut poster = None;
        let (row, bundle) = self.assemble(&mut manifest, |temp, manifest| {
            let content = fill(temp)?;
            if content.width_px == 0 || content.height_px == 0 {
                return Err(LibraryError::Invalid("zero-sized show".into()));
            }
            write_in_bundle(temp, SHOW_FILE, content.plan_json.as_bytes())?;
            if let Some(image) = &content.poster {
                image.as_ref().validate()?;
                let png = encode(image.as_ref(), Format::Png, 0)?;
                write_in_bundle(temp, POSTER_FILE, &png)?;
                manifest.poster = Some(POSTER_FILE.to_owned());
            }
            manifest.width_px = content.width_px;
            manifest.height_px = content.height_px;
            manifest.media = MediaRef {
                file: SHOW_FILE.to_owned(),
                bytes: content.plan_json.len() as u64,
            };
            manifest.scenes = Some(content.scenes);
            poster = content.poster;
            Ok(())
        })?;
        if let Some(image) = poster {
            self.thumbs.queue(row.id.clone(), bundle, Some(image));
        }
        Ok(self.item(row))
    }

    /// A show's plan as saved (`show.json`).
    pub fn show_plan(&self, id: &str) -> Result<String, LibraryError> {
        let item = self.get(id)?;
        if item.kind != Kind::Show {
            return Err(LibraryError::Invalid(format!("{id} is not a show")));
        }
        let path = item.bundle_path.join(SHOW_FILE);
        std::fs::read_to_string(&path).map_err(|e| LibraryError::io(path, e))
    }

    /// Save a show's plan (`show.json`, whole or not at all), its scene
    /// count and output size. A new `poster` (the first scene, while the
    /// show has never been recorded) replaces the poster and thumbnail.
    pub fn save_show_plan(
        &self,
        id: &str,
        json: &str,
        scenes: u32,
        size: (u32, u32),
        poster: Option<Image>,
    ) -> Result<Item, LibraryError> {
        let png = match &poster {
            Some(image) => {
                image.as_ref().validate()?;
                Some(encode(image.as_ref(), Format::Png, 0)?)
            }
            None => None,
        };
        let item = self.update_manifest(id, |bundle, manifest| {
            if manifest.kind != Kind::Show {
                return Err(LibraryError::Invalid(format!("{id} is not a show")));
            }
            write_in_bundle(bundle, SHOW_FILE, json.as_bytes())?;
            manifest.media.bytes = json.len() as u64;
            manifest.scenes = Some(scenes);
            if manifest.document.is_none() && size.0 > 0 && size.1 > 0 {
                manifest.width_px = size.0;
                manifest.height_px = size.1;
            }
            if let Some(png) = &png {
                write_in_bundle(bundle, POSTER_FILE, png)?;
                manifest.poster = Some(POSTER_FILE.to_owned());
            }
            Ok(())
        })?;
        if let Some(image) = poster {
            self.thumbs
                .queue(item.id.clone(), item.bundle_path.clone(), Some(image));
        }
        Ok(item)
    }

    /// A show was recorded (or recovered): its `project.json` is saved,
    /// with its length and output size. Marks it edited.
    pub fn set_show_recorded(
        &self,
        id: &str,
        project_json: &str,
        duration_ms: u64,
        size: (u32, u32),
        changed_unix_ms: i64,
    ) -> Result<Item, LibraryError> {
        self.update_manifest(id, |bundle, manifest| {
            if manifest.kind != Kind::Show {
                return Err(LibraryError::Invalid(format!("{id} is not a show")));
            }
            write_in_bundle(bundle, PROJECT_FILE, project_json.as_bytes())?;
            manifest.document = Some(PROJECT_FILE.to_owned());
            manifest.duration_ms = Some(duration_ms);
            if size.0 > 0 && size.1 > 0 {
                manifest.width_px = size.0;
                manifest.height_px = size.1;
            }
            manifest.edited = true;
            manifest.edited_unix_ms = Some(changed_unix_ms);
            Ok(())
        })
    }

    /// A recorded show's length and size changed (on every project save).
    pub fn set_show_info(
        &self,
        id: &str,
        duration_ms: u64,
        size: (u32, u32),
    ) -> Result<Item, LibraryError> {
        self.update_manifest(id, |_, manifest| {
            if manifest.kind != Kind::Show {
                return Err(LibraryError::Invalid(format!("{id} is not a show")));
            }
            manifest.duration_ms = Some(duration_ms);
            if size.0 > 0 && size.1 > 0 {
                manifest.width_px = size.0;
                manifest.height_px = size.1;
            }
            Ok(())
        })
    }
}
