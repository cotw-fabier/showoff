//! Show items and plans (ops 160 to 162, `WAVE_20261201054417.md`
//! decisions 1 and 2): `show.create` copies library items into a new show
//! bundle as slide and clip scenes, `show.get` reads the plan with every
//! scene's availability resolved now, `show.edit` applies one plan command
//! and saves `show.json`. The live session is in `show_session.rs`.
//!
//! `show.edit`'s `add_scenes` also takes `ids` (library items, copied into
//! the bundle like `show.create`'s) besides `media`; the core turns them
//! into media before the plan sees the command.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use showoff_dest::{AlphaMode, ColorProfile, Image, PixelFormat};
use showoff_timeline::{Media, PlanCommand, PlanError, SceneSource, ShowPlan, VideoDocument};
use showoff_types::{
    CaptureItem, CaptureKind, ContentReply, CoreError, ErrorCode, Event, LibraryChange,
    SceneAvailability, ShowCreateRequest, ShowEditRequest, ShowInfo,
};

use crate::services::ShowFilled;
use crate::storyboard::SlideSource;
use crate::{Core, now_unix_ms};

/// The largest output a show picks by itself (decision 10).
const MAX_OUTPUT: (u32, u32) = (3840, 2160);
/// The output when no display can be asked.
const FALLBACK_OUTPUT: (u32, u32) = (1920, 1080);

pub(crate) fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::InvalidArgument, message)
}

pub(crate) fn plan_error(op: &str, error: PlanError) -> CoreError {
    match error {
        PlanError::UnknownScene { scene } => {
            CoreError::new(ErrorCode::NotFound, format!("{op}: no scene {scene}"))
        }
        PlanError::Invalid { reason } => invalid(format!("{op}: {reason}")),
    }
}

fn io(path: &Path, e: impl std::fmt::Display) -> CoreError {
    CoreError::new(ErrorCode::Io, format!("{}: {e}", path.display()))
}

/// `size` scaled down (never up) to fit `max`, even sides.
pub(crate) fn capped(size: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let (w, h) = (f64::from(size.0.max(2)), f64::from(size.1.max(2)));
    let k = (f64::from(max.0) / w).min(f64::from(max.1) / h).min(1.0);
    let even = |v: f64| ((v.round() as u32).max(16)) & !1;
    (even(w * k), even(h * k))
}

/// The stage display: the setting, else the main display.
pub(crate) fn stage_display(
    content: &ContentReply,
    wanted: Option<u32>,
) -> Option<&showoff_types::Display> {
    wanted
        .and_then(|id| content.displays.iter().find(|d| d.id == id))
        .or_else(|| content.displays.iter().find(|d| d.main))
        .or_else(|| content.displays.first())
}

/// A display's size in pixels.
pub(crate) fn display_px(display: &showoff_types::Display) -> (u32, u32) {
    let px = |points: f64| (points * display.scale).round().max(2.0) as u32;
    (px(display.frame.w), px(display.frame.h))
}

/// A plain picture of `color` (`#rrggbbaa`), for the poster of a show with
/// no slide.
pub(crate) fn plain_poster(color: showoff_timeline::Color) -> Option<Image> {
    let (w, h) = (320u32, 180u32);
    let pixel = [color.r, color.g, color.b, 255];
    let data: Vec<u8> = pixel
        .iter()
        .copied()
        .cycle()
        .take((w * h * 4) as usize)
        .collect();
    Image::new(w, h, PixelFormat::Rgba8, AlphaMode::Opaque, data)
        .ok()
        .map(|image| image.with_color(ColorProfile::Srgb))
}

/// The first scene's picture, when it is a PNG slide.
fn first_picture(plan: &ShowPlan, bundle: &Path) -> Option<Image> {
    let scene = plan.scenes.first()?;
    let SceneSource::Slide { media } = &scene.source else {
        return None;
    };
    let path = bundle.join(&media.path);
    if path.extension().and_then(|e| e.to_str()) != Some("png") {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    crate::codec::decode_png(&bytes).ok()
}

/// Whether each scene can be shown now: slides and clips need their file,
/// live scenes their display or window (decision 2).
pub(crate) fn availability(
    plan: &ShowPlan,
    bundle: &Path,
    content: &Result<ContentReply, CoreError>,
) -> Vec<SceneAvailability> {
    plan.scenes
        .iter()
        .map(|scene| {
            let reason = match (&scene.source, content) {
                (SceneSource::Slide { media } | SceneSource::Clip { media, .. }, _) => {
                    (!bundle.join(&media.path).is_file()).then(|| "its file is missing".to_owned())
                }
                (_, Err(err)) => Some(format!("the screen cannot be read: {}", err.message)),
                (source, Ok(content)) => crate::show_session::resolve(source, content)
                    .err()
                    .map(|e| e.message),
            };
            SceneAvailability {
                scene: scene.id.clone(),
                available: reason.is_none(),
                reason,
            }
        })
        .collect()
}

/// Copy `sources` into `bundle` as media, one id per file (`m<n>`), ids
/// already used by `plan` skipped. Blocks.
fn copy_scene_media(
    bundle: &Path,
    plan: Option<&ShowPlan>,
    sources: &[SlideSource],
) -> Result<Vec<Media>, CoreError> {
    let mut by_path: HashMap<String, String> = HashMap::new();
    let mut taken: Vec<String> = Vec::new();
    if let Some(plan) = plan {
        for scene in &plan.scenes {
            if let Some(media) = scene.source.media() {
                by_path.insert(media.path.clone(), media.id.clone());
                taken.push(media.id.clone());
            }
        }
    }
    let mut out = Vec::new();
    for source in sources {
        let path = showoff_library::copy_media(bundle, &source.file)
            .map_err(|e| CoreError::new(ErrorCode::Io, e.to_string()))?;
        let id = match by_path.get(&path) {
            Some(id) => id.clone(),
            None => {
                let id = (1u32..)
                    .map(|n| format!("m{n}"))
                    .find(|id| !taken.contains(id))
                    .unwrap_or_else(|| format!("m{}", taken.len() + 1));
                taken.push(id.clone());
                by_path.insert(path.clone(), id.clone());
                id
            }
        };
        out.push(source.media(&id, &path));
    }
    Ok(out)
}

impl Core {
    /// A show item by id: kind `show`.
    pub(crate) async fn show_item(&self, op: &str, id: String) -> Result<CaptureItem, CoreError> {
        self.library_ready().await;
        let item = self.services.library.get(id).await?;
        if item.kind != CaptureKind::Show {
            return Err(invalid(format!("{op}: {} is not a show", item.id)));
        }
        Ok(item)
    }

    /// A show's plan as saved.
    pub(crate) async fn show_plan_of(
        &self,
        op: &str,
        item: &CaptureItem,
    ) -> Result<ShowPlan, CoreError> {
        let json = self.services.library.show_plan(item.id.clone()).await?;
        ShowPlan::from_json(&json).map_err(|e| {
            CoreError::new(
                ErrorCode::Io,
                format!("{op}: the plan of {} is unusable: {e}", item.id),
            )
        })
    }

    /// The output a new show picks: the stage display's pixels, capped.
    async fn default_output(&self) -> (u32, u32) {
        let wanted = self.settings.get().show_stage_display;
        match self.services.capture.content().await {
            Ok(content) => stage_display(&content, wanted)
                .map(|d| capped(display_px(d), MAX_OUTPUT))
                .unwrap_or(FALLBACK_OUTPUT),
            Err(_) => FALLBACK_OUTPUT,
        }
    }

    /// Make a show of library items (`show.create`): stills become slides,
    /// videos clips, in order; their files are copied into the bundle.
    /// Announces `library.changed {added}`.
    pub async fn show_create(&self, request: ShowCreateRequest) -> Result<CaptureItem, CoreError> {
        let op = "show.create";
        self.library_ready().await;
        let sources = if request.ids.is_empty() {
            Vec::new()
        } else {
            self.slide_sources(op, &request.ids).await?
        };
        let output = self.default_output().await;
        let title = request
            .title
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
        let plan_title = title.clone().unwrap_or_else(|| "Show".to_owned());
        let fill: crate::services::ShowFill = Box::new(move |bundle: &Path| {
            let media = copy_scene_media(bundle, None, &sources)?;
            let plan = ShowPlan::new(&plan_title, output, media);
            let poster = sources
                .first()
                .and_then(SlideSource::poster)
                .or_else(|| plain_poster(plan.background));
            Ok(ShowFilled {
                plan_json: plan.to_json(),
                size_px: (plan.output.width, plan.output.height),
                scenes: u32::try_from(plan.scenes.len()).unwrap_or(u32::MAX),
                poster,
            })
        });
        let item = self
            .services
            .library
            .create_show(title, now_unix_ms(), fill)
            .await?;
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Added,
            id: Some(item.id.clone()),
        });
        Ok(item)
    }

    async fn show_info(&self, item: &CaptureItem, plan: ShowPlan) -> Result<ShowInfo, CoreError> {
        let content = self.services.capture.content().await;
        let bundle = PathBuf::from(&item.bundle_path);
        let scenes = availability(&plan, &bundle, &content);
        let plan = serde_json::to_value(&plan).map_err(|e| invalid(e.to_string()))?;
        let duration_us = item
            .duration_ms
            .map(|ms| i64::try_from(ms).unwrap_or(i64::MAX / 1000) * 1000);
        Ok(ShowInfo {
            id: item.id.clone(),
            plan,
            scenes,
            recorded: duration_us.is_some(),
            duration_us,
        })
    }

    /// A show's plan, every scene's availability resolved now (`show.get`).
    pub async fn show_get(&self, id: String) -> Result<ShowInfo, CoreError> {
        let op = "show.get";
        let item = self.show_item(op, id).await?;
        let plan = self.show_plan_of(op, &item).await?;
        self.show_info(&item, plan).await
    }

    /// Change a show's plan and save it (`show.edit`). A refused command
    /// changes nothing. While the show has never been recorded, its poster
    /// follows the first scene.
    pub async fn show_edit(&self, request: ShowEditRequest) -> Result<ShowInfo, CoreError> {
        let op = "show.edit";
        let item = self.show_item(op, request.id).await?;
        if self.show_running(&item.id) {
            return Err(CoreError::new(
                ErrorCode::Busy,
                format!("{op}: the show is live"),
            ));
        }
        let mut plan = self.show_plan_of(op, &item).await?;
        let bundle = PathBuf::from(&item.bundle_path);
        let mut command = request.command;
        // `add_scenes {ids}`: library items, copied in as media.
        if command.get("op").and_then(Value::as_str) == Some("add_scenes")
            && let Some(Value::Array(ids)) = command.as_object_mut().and_then(|m| m.remove("ids"))
        {
            let ids: Vec<String> = ids
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            if !ids.is_empty() {
                let sources = self.slide_sources(op, &ids).await?;
                let copy_bundle = bundle.clone();
                let copy_plan = plan.clone();
                let media = crate::real::blocking(move || {
                    copy_scene_media(&copy_bundle, Some(&copy_plan), &sources)
                })
                .await?;
                let list = command
                    .as_object_mut()
                    .map(|m| m.entry("media").or_insert_with(|| Value::Array(Vec::new())));
                if let Some(Value::Array(list)) = list {
                    for m in media {
                        list.push(serde_json::to_value(m).map_err(|e| invalid(e.to_string()))?);
                    }
                }
            }
        }
        let command: PlanCommand =
            serde_json::from_value(command).map_err(|e| invalid(format!("{op}: {e}")))?;
        let first_before = plan.scenes.first().map(|s| s.source.clone());
        plan.apply(&command).map_err(|e| plan_error(op, e))?;
        let recorded = item.duration_ms.is_some();
        let first_after = plan.scenes.first().map(|s| s.source.clone());
        let poster = if !recorded && first_before != first_after {
            let poster_plan = plan.clone();
            let poster_bundle = bundle.clone();
            crate::real::blocking(move || {
                Ok(first_picture(&poster_plan, &poster_bundle)
                    .or_else(|| plain_poster(poster_plan.background)))
            })
            .await?
        } else {
            None
        };
        let item = self
            .services
            .library
            .save_show_plan(
                item.id.clone(),
                plan.to_json(),
                u32::try_from(plan.scenes.len()).unwrap_or(u32::MAX),
                (plan.output.width, plan.output.height),
                poster,
            )
            .await?;
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Updated,
            id: Some(item.id.clone()),
        });
        self.show_info(&item, plan).await
    }
}

impl Core {
    /// Draw every angle at the playhead into a texture
    /// (`video.angles_attach`).
    pub async fn video_angles_attach(
        &self,
        request: showoff_types::AnglesAttachRequest,
    ) -> Result<showoff_types::AnglesInfo, CoreError> {
        let width = request.width.unwrap_or(960);
        if !(64..=4096).contains(&width) {
            return Err(invalid("video.angles_attach: width must be 64 to 4096"));
        }
        self.video
            .angles_attach(request.session, request.texture, width)
            .await
    }

    /// Stop drawing the angle grid (`video.angles_detach`).
    pub async fn video_angles_detach(&self, session: u64) -> Result<(), CoreError> {
        self.video.angles_detach(session).await
    }
}

/// Delete the `sources/<n>/` directories of `bundle` that `document` does
/// not use (an earlier take's, at close, as voiceover takes).
pub(crate) fn remove_unused_sources(bundle: &Path, document: &VideoDocument) {
    let dir = bundle.join(showoff_library::SOURCES_DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let prefix = format!("{}/{name}/", showoff_library::SOURCES_DIR);
        if document.media.iter().any(|m| m.path.starts_with(&prefix)) {
            continue;
        }
        match std::fs::remove_dir_all(entry.path()) {
            Ok(()) => log::info!("show: removed the unused source {prefix}"),
            Err(e) => log::warn!("show: {}: {}", prefix, io(&entry.path(), e).message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_are_capped_and_even() {
        assert_eq!(capped((5120, 2880), MAX_OUTPUT), (3840, 2160));
        assert_eq!(capped((3456, 2234), MAX_OUTPUT), (3342, 2160));
        assert_eq!(capped((1919, 1081), MAX_OUTPUT), (1918, 1080));
    }
}
