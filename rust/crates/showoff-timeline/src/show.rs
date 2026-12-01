//! Live show plans (wave 20261201054417): scenes, their sources, plan
//! commands and validation; and the angle and scene records a show document
//! keeps.

use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};
use showoff_annot::{Color, Rect};

use crate::model::{MAX_OUTPUT_PX, MIN_OUTPUT_PX, Media, MediaKind};

/// The plan format version written into every plan.
pub const SHOW_PLAN_VERSION: u32 = 1;

/// Highest scene key (keys are 1 to 9).
pub const MAX_SCENE_KEY: u8 = 9;

fn tri_state<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

fn one() -> u32 {
    1
}

/// What a scene shows, as a word: `"slide"`, `"clip"`, `"display"`,
/// `"window"`, `"region"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneKind {
    /// An image.
    Slide,
    /// A video file.
    Clip,
    /// A whole display, recorded live.
    Display,
    /// A window, recorded live.
    Window,
    /// A rectangle of a display, recorded live.
    Region,
}

impl SceneKind {
    /// Whether scenes of this kind are recorded live.
    pub fn is_live(self) -> bool {
        matches!(
            self,
            SceneKind::Display | SceneKind::Window | SceneKind::Region
        )
    }
}

/// What a scene shows. JSON tagged on `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SceneSource {
    /// An image (copied into the bundle's `media/`).
    Slide {
        /// The image.
        media: Media,
    },
    /// A video file (copied), played from `in_us` to `out_us`.
    Clip {
        /// The video.
        media: Media,
        /// Source time it starts at; absent: 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_us: Option<i64>,
        /// Source time it ends at (exclusive); absent: the file's end.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        out_us: Option<i64>,
    },
    /// A whole display.
    Display {
        /// The display id.
        display: u32,
    },
    /// A window.
    Window {
        /// The window id when the scene was picked.
        window: u32,
        /// Its app's bundle id, to find it again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app_bundle_id: Option<String>,
        /// Its app's name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app_name: Option<String>,
        /// Its title when picked.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// A rectangle of a display.
    Region {
        /// The display id.
        display: u32,
        /// Display-local points.
        rect: Rect,
    },
}

impl SceneSource {
    /// Its kind.
    pub fn kind(&self) -> SceneKind {
        match self {
            SceneSource::Slide { .. } => SceneKind::Slide,
            SceneSource::Clip { .. } => SceneKind::Clip,
            SceneSource::Display { .. } => SceneKind::Display,
            SceneSource::Window { .. } => SceneKind::Window,
            SceneSource::Region { .. } => SceneKind::Region,
        }
    }

    /// Whether it is recorded live (display, window, region).
    pub fn is_live(&self) -> bool {
        self.kind().is_live()
    }

    /// The media of a slide or clip.
    pub fn media(&self) -> Option<&Media> {
        match self {
            SceneSource::Slide { media } | SceneSource::Clip { media, .. } => Some(media),
            _ => None,
        }
    }

    /// A clip's in and out points, defaults applied; `None` otherwise.
    pub fn clip_range(&self) -> Option<(i64, i64)> {
        match self {
            SceneSource::Clip {
                media,
                in_us,
                out_us,
            } => Some((in_us.unwrap_or(0), out_us.unwrap_or(media.duration_us))),
            _ => None,
        }
    }

    /// Whether two live sources record the same thing (decision 2): the
    /// same display, the same window id, or the same display and rectangle.
    /// Slides and clips never share a target.
    pub fn same_target(&self, other: &SceneSource) -> bool {
        match (self, other) {
            (SceneSource::Display { display: a }, SceneSource::Display { display: b }) => a == b,
            (SceneSource::Window { window: a, .. }, SceneSource::Window { window: b, .. }) => {
                a == b
            }
            (
                SceneSource::Region {
                    display: a,
                    rect: ra,
                },
                SceneSource::Region {
                    display: b,
                    rect: rb,
                },
            ) => a == b && ra == rb,
            _ => false,
        }
    }

    /// The label a new scene of this source gets.
    fn default_label(&self) -> String {
        match self {
            SceneSource::Slide { media } | SceneSource::Clip { media, .. } => {
                let name = media.original_name.as_deref().unwrap_or(&media.path);
                let file = name.rsplit('/').next().unwrap_or(name);
                match file.rsplit_once('.') {
                    Some((stem, _)) if !stem.is_empty() => stem.to_string(),
                    _ => file.to_string(),
                }
            }
            SceneSource::Display { display } => format!("Display {display}"),
            SceneSource::Window {
                window,
                app_name,
                title,
                ..
            } => match (app_name.as_deref(), title.as_deref()) {
                (Some(a), Some(t)) if !a.is_empty() && !t.is_empty() => format!("{a}: {t}"),
                (Some(a), _) if !a.is_empty() => a.to_string(),
                (_, Some(t)) if !t.is_empty() => t.to_string(),
                _ => format!("Window {window}"),
            },
            SceneSource::Region { display, .. } => format!("Region on display {display}"),
        }
    }

    fn check(&self) -> Result<(), String> {
        match self {
            SceneSource::Slide { media } => {
                if media.kind != MediaKind::Image {
                    return Err(format!("slide media {} is not an image", media.id));
                }
            }
            SceneSource::Clip { media, .. } => {
                if media.kind != MediaKind::Video {
                    return Err(format!("clip media {} is not a video", media.id));
                }
                let (i, o) = self.clip_range().unwrap_or((0, 0));
                if !(0 <= i && i < o && o <= media.duration_us) {
                    return Err(format!(
                        "clip media {}: in {i} and out {o} must satisfy 0 <= in < out <= {}",
                        media.id, media.duration_us
                    ));
                }
            }
            SceneSource::Region { rect, .. } => {
                if !rect.is_finite() || rect.w <= 0.0 || rect.h <= 0.0 {
                    return Err("a region needs a rectangle of positive size".into());
                }
            }
            SceneSource::Display { .. } | SceneSource::Window { .. } => {}
        }
        if let Some(m) = self.media()
            && (m.id.is_empty() || m.instance_of.is_some())
        {
            return Err(format!(
                "scene media {:?} must be a plain media entry",
                m.id
            ));
        }
        Ok(())
    }
}

/// One scene of a show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    /// Unique in the plan, `"scene-<n>"`.
    pub id: String,
    /// Shown in the planner, the HUD and the editor.
    pub label: String,
    /// Its key, 1 to 9, unique.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<u8>,
    /// Presenter notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Crop to fill the output instead of fitting inside it.
    #[serde(default)]
    pub fill: bool,
    /// What it shows.
    pub source: SceneSource,
}

/// A show's output size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanOutput {
    /// Width, even.
    pub width: u32,
    /// Height, even.
    pub height: u32,
}

fn black() -> Color {
    Color::rgb(0, 0, 0)
}

/// A show plan: the bundle's `show.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowPlan {
    /// [`SHOW_PLAN_VERSION`].
    pub version: u32,
    /// The show's title.
    #[serde(default)]
    pub title: String,
    /// Output size; every scene is fitted (or filled) into it.
    pub output: PlanOutput,
    /// Behind fitted scenes.
    #[serde(default = "black")]
    pub background: Color,
    /// The display the stage goes on; absent: the setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_display: Option<u32>,
    /// The scenes, in order.
    #[serde(default)]
    pub scenes: Vec<Scene>,
    /// The number in the next new scene's id. Only grows.
    #[serde(default = "one")]
    pub next_scene: u32,
}

/// One live source the show records: a target and the scenes showing it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveSource {
    /// The first scene's source.
    pub source: SceneSource,
    /// Every scene showing this target, in plan order.
    pub scenes: Vec<String>,
}

/// One edit of a [`ShowPlan`]. Tagged on `op` in JSON, snake case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PlanCommand {
    /// Add scenes: media as slides (images) or clips (videos), then live
    /// sources.
    AddScenes {
        /// Library items' media.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        media: Vec<Media>,
        /// Display, window or region sources.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        live: Vec<SceneSource>,
        /// Insert before the scene at this index; absent: at the end.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_index: Option<u32>,
    },
    /// Remove a scene.
    Remove {
        /// The scene.
        scene: String,
    },
    /// Move a scene to position `index` (clamped).
    Reorder {
        /// The scene.
        scene: String,
        /// Its new position.
        index: u32,
    },
    /// Replace a scene's source.
    Source {
        /// The scene.
        scene: String,
        /// The new source.
        source: SceneSource,
    },
    /// Change a scene's label, key, notes or fill. Absent: unchanged.
    Set {
        /// The scene.
        scene: String,
        /// New label.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// New key 1 to 9 (taken from another scene if it has it); `null`
        /// clears.
        #[serde(
            default,
            deserialize_with = "tri_state",
            skip_serializing_if = "Option::is_none"
        )]
        key: Option<Option<u8>>,
        /// New notes; `null` or empty clears.
        #[serde(
            default,
            deserialize_with = "tri_state",
            skip_serializing_if = "Option::is_none"
        )]
        notes: Option<Option<String>>,
        /// Fill instead of fit.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<bool>,
    },
    /// Rename the show.
    Title {
        /// The new title.
        title: String,
    },
    /// Set the output size (clamped to 16..8192, rounded down to even).
    Output {
        /// Width.
        width: u32,
        /// Height.
        height: u32,
    },
    /// Set the colour behind fitted scenes.
    Background {
        /// The colour.
        color: Color,
    },
    /// Set or clear the stage display.
    StageDisplay {
        /// The display; absent clears.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<u32>,
    },
}

/// Why a plan command or plan was refused. JSON:
/// `{"code":"unknown_scene","scene":"scene-9"}`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum PlanError {
    /// No scene has this id.
    #[error("no scene with id {scene}")]
    UnknownScene {
        /// The id asked for.
        scene: String,
    },
    /// A value is out of range or malformed.
    #[error("invalid: {reason}")]
    Invalid {
        /// What is wrong.
        reason: String,
    },
}

fn invalid(reason: impl Into<String>) -> PlanError {
    PlanError::Invalid {
        reason: reason.into(),
    }
}

/// What a plan command changed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlanApplied {
    /// Scene ids added or changed, each once.
    pub scenes: Vec<String>,
}

impl PlanApplied {
    fn touch(&mut self, id: &str) {
        if !self.scenes.iter().any(|s| s == id) {
            self.scenes.push(id.to_string());
        }
    }
}

fn even_side(v: u32) -> u32 {
    (v.clamp(MIN_OUTPUT_PX, MAX_OUTPUT_PX)) & !1
}

impl ShowPlan {
    /// A new plan (`show.create`): the media as slide and clip scenes in
    /// order, keys 1 to 9 given out in order, output `output` (clamped,
    /// even), background black. Audio media are left out.
    pub fn new(title: &str, output: (u32, u32), media: Vec<Media>) -> ShowPlan {
        let mut plan = ShowPlan {
            version: SHOW_PLAN_VERSION,
            title: title.to_string(),
            output: PlanOutput {
                width: even_side(output.0),
                height: even_side(output.1),
            },
            background: black(),
            stage_display: None,
            scenes: vec![],
            next_scene: 1,
        };
        let usable: Vec<Media> = media
            .into_iter()
            .filter(|m| m.kind != MediaKind::Audio)
            .collect();
        if !usable.is_empty() {
            // Media with clashing ids are skipped one by one.
            for m in usable {
                let _ = plan.apply(&PlanCommand::AddScenes {
                    media: vec![m],
                    live: vec![],
                    at_index: None,
                });
            }
        }
        plan
    }

    /// The plan as JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| String::from("{}"))
    }

    /// Read a plan from JSON and check it.
    pub fn from_json(json: &str) -> Result<ShowPlan, PlanError> {
        let mut plan: ShowPlan =
            serde_json::from_str(json).map_err(|e| invalid(format!("not a show plan: {e}")))?;
        if plan.version > SHOW_PLAN_VERSION {
            return Err(invalid(format!(
                "plan version {} is newer than this build reads ({SHOW_PLAN_VERSION})",
                plan.version
            )));
        }
        plan.check().map_err(invalid)?;
        plan.version = SHOW_PLAN_VERSION;
        Ok(plan)
    }

    /// Check the invariants every command keeps: unique non-empty ids, keys
    /// 1 to 9 and unique, valid sources, one path per media id, an even
    /// output within 16..8192, `next_scene` above every `scene-<n>` id.
    pub fn check(&self) -> Result<(), String> {
        let mut ids = HashSet::new();
        let mut keys = HashSet::new();
        let mut media: Vec<&Media> = vec![];
        for s in &self.scenes {
            if s.id.is_empty() {
                return Err("a scene has an empty id".into());
            }
            if !ids.insert(s.id.as_str()) {
                return Err(format!("scene id {} is used twice", s.id));
            }
            if let Some(n) = scene_number(&s.id)
                && n >= self.next_scene
            {
                return Err(format!(
                    "scene id {} is not below next_scene {}",
                    s.id, self.next_scene
                ));
            }
            if let Some(k) = s.key {
                if !(1..=MAX_SCENE_KEY).contains(&k) {
                    return Err(format!("scene {} has key {k}, not 1 to 9", s.id));
                }
                if !keys.insert(k) {
                    return Err(format!("key {k} is used twice"));
                }
            }
            s.source
                .check()
                .map_err(|e| format!("scene {}: {e}", s.id))?;
            if let Some(m) = s.source.media() {
                match media.iter().find(|o| o.id == m.id) {
                    Some(o) if o.path != m.path || o.kind != m.kind => {
                        return Err(format!("media id {} names two files", m.id));
                    }
                    Some(_) => {}
                    None => media.push(m),
                }
            }
        }
        let ok = |v: u32| (MIN_OUTPUT_PX..=MAX_OUTPUT_PX).contains(&v) && v.is_multiple_of(2);
        if !ok(self.output.width) || !ok(self.output.height) {
            return Err(format!(
                "output {}x{} must be even and within {MIN_OUTPUT_PX}..{MAX_OUTPUT_PX}",
                self.output.width, self.output.height
            ));
        }
        Ok(())
    }

    /// The scene with this id.
    pub fn scene(&self, id: &str) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.id == id)
    }

    /// The scene with this key.
    pub fn scene_for_key(&self, key: u8) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.key == Some(key))
    }

    /// The scene `by` places after `from` in plan order (negative: before),
    /// clamped to the first and last; `None` for an unknown `from` or an
    /// empty plan. `→` is `step(current, 1)`, `←` is `step(current, -1)`.
    pub fn step(&self, from: &str, by: i32) -> Option<&Scene> {
        let i = self.scenes.iter().position(|s| s.id == from)? as i64;
        let last = self.scenes.len() as i64 - 1;
        let j = (i + i64::from(by)).clamp(0, last.max(0));
        self.scenes.get(j as usize)
    }

    /// The live sources the show records, one per target (decision 2), in
    /// the order of each target's first scene.
    pub fn live_sources(&self) -> Vec<LiveSource> {
        let mut out: Vec<LiveSource> = vec![];
        for s in self.scenes.iter().filter(|s| s.source.is_live()) {
            match out.iter_mut().find(|l| l.source.same_target(&s.source)) {
                Some(l) => l.scenes.push(s.id.clone()),
                None => out.push(LiveSource {
                    source: s.source.clone(),
                    scenes: vec![s.id.clone()],
                }),
            }
        }
        out
    }

    fn index_of(&self, id: &str) -> Result<usize, PlanError> {
        self.scenes
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| PlanError::UnknownScene { scene: id.into() })
    }

    fn free_key(&self) -> Option<u8> {
        (1..=MAX_SCENE_KEY).find(|k| self.scene_for_key(*k).is_none())
    }

    /// Apply one command. On an error the plan is unchanged.
    pub fn apply(&mut self, cmd: &PlanCommand) -> Result<PlanApplied, PlanError> {
        let mut next = self.clone();
        let mut out = PlanApplied::default();
        next.exec(cmd, &mut out)?;
        next.check()
            .map_err(|e| invalid(format!("the result is inconsistent: {e}")))?;
        *self = next;
        Ok(out)
    }

    fn exec(&mut self, cmd: &PlanCommand, out: &mut PlanApplied) -> Result<(), PlanError> {
        match cmd {
            PlanCommand::AddScenes {
                media,
                live,
                at_index,
            } => {
                if media.is_empty() && live.is_empty() {
                    return Err(invalid("nothing to add"));
                }
                let mut sources = Vec::with_capacity(media.len() + live.len());
                for m in media {
                    sources.push(match m.kind {
                        MediaKind::Image => SceneSource::Slide { media: m.clone() },
                        MediaKind::Video => SceneSource::Clip {
                            media: m.clone(),
                            in_us: None,
                            out_us: None,
                        },
                        MediaKind::Audio => {
                            return Err(invalid(format!("media {} is audio", m.id)));
                        }
                    });
                }
                for l in live {
                    if !l.is_live() {
                        return Err(invalid("live sources are displays, windows or regions"));
                    }
                    sources.push(l.clone());
                }
                let at =
                    at_index.map_or(self.scenes.len(), |i| (i as usize).min(self.scenes.len()));
                for (at, source) in (at..).zip(sources) {
                    let id = format!("scene-{}", self.next_scene);
                    self.next_scene += 1;
                    let scene = Scene {
                        id: id.clone(),
                        label: source.default_label(),
                        key: self.free_key(),
                        notes: None,
                        fill: false,
                        source,
                    };
                    self.scenes.insert(at, scene);
                    out.touch(&id);
                }
                Ok(())
            }
            PlanCommand::Remove { scene } => {
                let i = self.index_of(scene)?;
                self.scenes.remove(i);
                Ok(())
            }
            PlanCommand::Reorder { scene, index } => {
                let i = self.index_of(scene)?;
                let s = self.scenes.remove(i);
                let j = (*index as usize).min(self.scenes.len());
                self.scenes.insert(j, s);
                if i != j {
                    out.touch(scene);
                }
                Ok(())
            }
            PlanCommand::Source { scene, source } => {
                let i = self.index_of(scene)?;
                self.scenes[i].source = source.clone();
                out.touch(scene);
                Ok(())
            }
            PlanCommand::Set {
                scene,
                label,
                key,
                notes,
                fill,
            } => {
                let i = self.index_of(scene)?;
                if let Some(Some(k)) = key {
                    if !(1..=MAX_SCENE_KEY).contains(k) {
                        return Err(invalid(format!("key {k} is not 1 to 9")));
                    }
                    let mut stolen = vec![];
                    for (j, s) in self.scenes.iter_mut().enumerate() {
                        if j != i && s.key == Some(*k) {
                            s.key = None;
                            stolen.push(s.id.clone());
                        }
                    }
                    for id in stolen {
                        out.touch(&id);
                    }
                }
                let s = &mut self.scenes[i];
                if let Some(l) = label {
                    s.label = l.clone();
                }
                if let Some(k) = key {
                    s.key = *k;
                }
                if let Some(n) = notes {
                    s.notes = n.clone().filter(|n| !n.is_empty());
                }
                if let Some(f) = fill {
                    s.fill = *f;
                }
                out.touch(scene);
                Ok(())
            }
            PlanCommand::Title { title } => {
                self.title = title.clone();
                Ok(())
            }
            PlanCommand::Output { width, height } => {
                if *width == 0 || *height == 0 {
                    return Err(invalid("output sides must be above 0"));
                }
                self.output = PlanOutput {
                    width: even_side(*width),
                    height: even_side(*height),
                };
                Ok(())
            }
            PlanCommand::Background { color } => {
                self.background = *color;
                Ok(())
            }
            PlanCommand::StageDisplay { display } => {
                self.stage_display = *display;
                Ok(())
            }
        }
    }
}

/// `n` of a `"scene-<n>"` id.
fn scene_number(id: &str) -> Option<u32> {
    id.strip_prefix("scene-")?.parse().ok()
}

/// A recorded live source of a show document. JSON:
/// `{"id":"a1","media":"src-1","label":"Main display","scenes":["scene-3"]}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Angle {
    /// Unique among the document's angles.
    pub id: String,
    /// Its media (a video with `show_offset_us`).
    pub media: String,
    /// Its first scene's label.
    pub label: String,
    /// The plan scenes it served.
    #[serde(default)]
    pub scenes: Vec<String>,
}

/// A plan scene as a show document keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneInfo {
    /// The plan's scene id.
    pub id: String,
    /// Its label.
    pub label: String,
    /// Its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<u8>,
    /// What it shows.
    pub kind: SceneKind,
    /// Slide or clip: its media; live: its source's media (absent if it was
    /// not recorded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    /// Live: its angle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<String>,
    /// Fill instead of fit.
    #[serde(default)]
    pub fill: bool,
    /// Presenter notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Clip: in point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_us: Option<i64>,
    /// Clip: out point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_us: Option<i64>,
}
