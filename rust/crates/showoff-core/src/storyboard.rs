//! `storyboard.create` and `video.add_media` (ops 140 and 141,
//! `WAVE_20261201002821.md` decisions 2, 4 and 5): library items become
//! slides, their files copied into the bundle so the storyboard never
//! depends on the items it was made from.

use std::path::{Path, PathBuf};

use showoff_dest::Image;
use showoff_timeline::{Media, StoryboardDefaults, VideoCommand, VideoDocument, storyboard_output};
use showoff_types::{
    CaptureItem, CaptureKind, CoreError, ErrorCode, Event, LibraryChange, StoryboardCreateRequest,
    VideoAddMediaRequest, VideoState,
};

use crate::services::StoryboardFilled;
use crate::{Core, now_unix_ms};

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::InvalidArgument, message)
}

fn library_error(e: showoff_library::LibraryError) -> CoreError {
    CoreError::new(ErrorCode::Io, e.to_string())
}

/// A library item as a slide: which file to copy and what it is.
#[derive(Debug, Clone)]
pub(crate) struct SlideSource {
    pub(crate) file: PathBuf,
    /// Its poster, for a storyboard's own poster: a PNG.
    picture: Option<PathBuf>,
    kind: CaptureKind,
    width_px: u32,
    height_px: u32,
    duration_us: i64,
    audio_channels: Vec<u32>,
    name: String,
}

impl SlideSource {
    /// A still slides its picture as edited (annotations baked in); a video
    /// its recorded file (its own edits are not applied).
    pub(crate) fn of(op: &str, item: &CaptureItem) -> Result<Self, CoreError> {
        let name = item
            .source
            .original_name
            .clone()
            .unwrap_or_else(|| item.title.clone());
        match item.kind {
            CaptureKind::Still => Ok(Self {
                file: PathBuf::from(&item.media_path),
                picture: Some(PathBuf::from(&item.media_path)),
                kind: item.kind,
                width_px: item.width_px,
                height_px: item.height_px,
                duration_us: 0,
                audio_channels: Vec::new(),
                name,
            }),
            CaptureKind::Video => {
                let Some(duration_ms) = item.duration_ms else {
                    return Err(invalid(format!("{op}: {} is still recording", item.id)));
                };
                let tracks = item.tracks.unwrap_or(showoff_types::RecordedTracks {
                    system_audio: false,
                    mic: false,
                    input: false,
                });
                let mut audio_channels = Vec::new();
                if tracks.system_audio {
                    audio_channels.push(2);
                }
                if tracks.mic {
                    audio_channels.push(1);
                }
                Ok(Self {
                    file: PathBuf::from(&item.source_path),
                    picture: Some(Path::new(&item.bundle_path).join(showoff_library::POSTER_FILE)),
                    kind: item.kind,
                    width_px: item.width_px,
                    height_px: item.height_px,
                    duration_us: i64::try_from(duration_ms)
                        .unwrap_or(i64::MAX / 1000)
                        .saturating_mul(1000),
                    audio_channels,
                    name,
                })
            }
            CaptureKind::Storyboard | CaptureKind::Show => Err(invalid(format!(
                "{op}: {} is a {}; it cannot be a slide",
                item.id,
                if item.kind == CaptureKind::Show {
                    "show"
                } else {
                    "storyboard"
                }
            ))),
        }
    }

    /// Copy the file into `bundle` and describe it as media `id`. Blocks.
    pub(crate) fn copy_into(&self, bundle: &Path, id: &str) -> Result<Media, CoreError> {
        let path = showoff_library::copy_media(bundle, &self.file).map_err(library_error)?;
        Ok(self.media(id, &path))
    }

    /// This slide as media `id` at `path` (bundle-relative).
    pub(crate) fn media(&self, id: &str, path: &str) -> Media {
        let mut media = match self.kind {
            CaptureKind::Video => Media::video(
                id,
                path,
                self.duration_us,
                self.width_px,
                self.height_px,
                &self.audio_channels,
            ),
            _ => Media::image(id, path, self.width_px, self.height_px),
        };
        media.original_name = Some(self.name.clone());
        media
    }

    /// The picture, decoded, for a poster. Blocks.
    pub(crate) fn poster(&self) -> Option<Image> {
        let path = self.picture.as_ref()?;
        let bytes = std::fs::read(path).ok()?;
        crate::codec::decode_png(&bytes).ok()
    }
}

/// The smallest `s<n>` no media of `document` uses.
pub(crate) fn free_media_id(document: &VideoDocument, taken: &[String]) -> String {
    (1u32..)
        .map(|n| format!("s{n}"))
        .find(|id| document.media(id).is_none() && !taken.contains(id))
        .unwrap_or_else(|| format!("s{}", document.media.len() + taken.len() + 1))
}

impl Core {
    pub(crate) async fn slide_sources(
        &self,
        op: &str,
        ids: &[String],
    ) -> Result<Vec<SlideSource>, CoreError> {
        if ids.is_empty() {
            return Err(invalid(format!("{op}: no items")));
        }
        self.library_ready().await;
        let mut sources = Vec::new();
        for id in ids {
            let item = self.services.library.get(id.clone()).await?;
            sources.push(SlideSource::of(op, &item)?);
        }
        Ok(sources)
    }

    /// Make a storyboard of library items, in order (`storyboard.create`):
    /// images `slide_image_ms` each, videos at their length with their
    /// sound; the output from the largest slide. Announces `library.changed
    /// {added}`.
    pub async fn storyboard_create(
        &self,
        request: StoryboardCreateRequest,
    ) -> Result<CaptureItem, CoreError> {
        let sources = self
            .slide_sources("storyboard.create", &request.ids)
            .await?;
        let image_us = i64::from(self.settings.get().slide_image_ms) * 1000;
        let fill: crate::services::StoryboardFill = Box::new(move |bundle: &Path| {
            let mut slides = Vec::new();
            for (n, source) in sources.iter().enumerate() {
                slides.push(source.copy_into(bundle, &format!("s{}", n + 1))?);
            }
            let output = storyboard_output(&slides);
            let document = VideoDocument::new_storyboard(
                slides,
                output,
                StoryboardDefaults {
                    image_us,
                    ..StoryboardDefaults::default()
                },
            );
            Ok(StoryboardFilled {
                project_json: document.to_json(),
                size_px: (document.output.width_px, document.output.height_px),
                duration_ms: u64::try_from(document.duration_us() / 1000).unwrap_or(0),
                slides: u32::try_from(document.slides().len()).unwrap_or(u32::MAX),
                poster: sources.first().and_then(SlideSource::poster),
            })
        });
        let title = request.title.filter(|t| !t.trim().is_empty());
        let item = self
            .services
            .library
            .create_storyboard(title, now_unix_ms(), fill)
            .await?;
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Added,
            id: Some(item.id.clone()),
        });
        Ok(item)
    }

    /// Add library items to a video session (`video.add_media`): their files
    /// are copied into the session's bundle (`media/`, once by content), and
    /// they become slides at `at_index` (a storyboard) or at the end (a
    /// recording), as one undo step. A file already in the document becomes
    /// a new instance of it.
    pub async fn video_add_media(
        &self,
        request: VideoAddMediaRequest,
    ) -> Result<VideoState, CoreError> {
        let op = "video.add_media";
        let (_, bundle, document) = self.video.document(op, request.session).await?;
        let sources = self.slide_sources(op, &request.ids).await?;
        let media = crate::real::blocking(move || {
            let mut media: Vec<Media> = Vec::new();
            let mut taken: Vec<String> = Vec::new();
            for source in &sources {
                // The same file again: the model makes it a new instance.
                let path =
                    showoff_library::copy_media(&bundle, &source.file).map_err(library_error)?;
                let id = document
                    .media
                    .iter()
                    .find(|m| m.path == path && m.instance_of.is_none())
                    .map(|m| m.id.clone())
                    .unwrap_or_else(|| free_media_id(&document, &taken));
                taken.push(id.clone());
                media.push(source.media(&id, &path));
            }
            Ok(media)
        })
        .await?;
        let image_us = i64::from(self.settings.get().slide_image_ms) * 1000;
        let command = VideoCommand::AddMedia {
            media,
            at_index: request.at_index,
            image_us: Some(image_us),
        };
        self.video.apply(request.session, command, None).await
    }
}
