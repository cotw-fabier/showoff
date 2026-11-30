//! The data shapes of the contract (`docs/notes/WAVE_20261130153507.md`).
//!
//! Field names are the wire names. Rects are in points; pixel sizes are
//! integers named `width_px` and `height_px`; times are `…_unix_ms`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{CoreError, ErrorCode};

/// A rectangle in points. Global rects use CoreGraphics global space: origin
/// at the top-left of the main display, y down.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

/// A display that can be captured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Display {
    /// The CoreGraphics display id.
    pub id: u32,
    /// The display's localized name.
    pub name: String,
    /// Frame in global points.
    pub frame: Rect,
    /// Backing scale factor (pixels per point).
    pub scale: f64,
    /// Whether this is the main display.
    pub main: bool,
}

/// A window that can be captured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// The CoreGraphics window id.
    pub id: u32,
    /// The window title; may be empty.
    pub title: String,
    /// The owning application's name.
    pub app: String,
    /// The owning application's bundle id; may be empty.
    pub bundle_id: String,
    /// The owning process.
    pub pid: i32,
    /// Frame in global points.
    pub frame: Rect,
    /// The window layer; 0 is the normal layer.
    pub layer: i32,
    /// Position front to back; 0 is frontmost.
    pub z: u32,
    /// The display holding most of the window.
    pub display: u32,
}

/// What to capture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// A whole display.
    Display {
        /// The display id.
        display: u32,
    },
    /// Part of a display.
    Region {
        /// The display id.
        display: u32,
        /// The part, in display-local points.
        rect: Rect,
    },
    /// One window.
    Window {
        /// The window id.
        window: u32,
    },
    /// The region captured last time (`Settings::last_region`).
    LastRegion,
}

/// Still or video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureKind {
    /// A screenshot.
    Still,
    /// A recording.
    Video,
}

/// What kind of thing a capture was taken of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// A whole display.
    Display,
    /// Part of a display.
    Region,
    /// One window.
    Window,
}

/// Where a capture came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureSource {
    /// Display, region or window.
    pub kind: SourceKind,
    /// The application, for a window capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// The window title, for a window capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    /// The display, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<u32>,
}

/// One capture in the library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureItem {
    /// The library id.
    pub id: String,
    /// Still or video.
    pub kind: CaptureKind,
    /// When it was taken, milliseconds since the Unix epoch.
    pub created_unix_ms: u64,
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
    /// Pixels per point at capture time.
    pub scale: f64,
    /// The display title.
    pub title: String,
    /// Where it came from.
    pub source: CaptureSource,
    /// The bundle directory.
    pub bundle_path: String,
    /// The picture to show and export as a file: the edited image once the
    /// capture has edits, otherwise the source media. `width_px` and
    /// `height_px` are this file's.
    pub media_path: String,
    /// The source media file inside the bundle: what was captured, never
    /// changed by editing.
    pub source_path: String,
    /// The thumbnail file inside the bundle.
    pub thumb_path: String,
    /// Whether the capture has edits.
    pub edited: bool,
    /// Size of the source media in bytes.
    pub bytes: u64,
}

/// An image format for stills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StillFormat {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// WebP.
    Webp,
}

/// A region of a display, in display-local points.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DisplayRegion {
    /// The display id.
    pub display: u32,
    /// The region, in display-local points.
    pub rect: Rect,
}

/// The user's settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// The accelerator that opens the capture overlay, for example
    /// `cmd+shift+2`.
    pub primary_shortcut: String,
    /// Copy every capture to the clipboard.
    pub copy_after_capture: bool,
    /// Save every capture as a file in `export_dir`.
    pub save_after_capture: bool,
    /// Show the corner thumbnail after a capture.
    pub show_thumbnail: bool,
    /// The format of saved stills.
    pub still_format: StillFormat,
    /// JPEG (and lossy WebP) quality, 1 to 100.
    pub jpeg_quality: u8,
    /// Where saved exports go.
    pub export_dir: String,
    /// Where capture bundles live.
    pub library_dir: String,
    /// Delete captures older than this many days; `null` keeps them.
    pub retention_days: Option<u32>,
    /// The last region captured, for "last region again".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_region: Option<DisplayRegion>,
}

impl Settings {
    /// The settings a fresh install starts with (wave decisions 3 and 4).
    /// The two directories depend on the data root, so the caller gives them.
    pub fn defaults(export_dir: impl Into<String>, library_dir: impl Into<String>) -> Self {
        Self {
            primary_shortcut: "cmd+shift+2".to_owned(),
            copy_after_capture: true,
            save_after_capture: false,
            show_thumbnail: true,
            still_format: StillFormat::Png,
            jpeg_quality: 90,
            export_dir: export_dir.into(),
            library_dir: library_dir.into(),
            retention_days: None,
            last_region: None,
        }
    }

    /// These settings with the keys of `patch` replaced (`settings.set`).
    ///
    /// `patch` is a JSON object, or `null` for no change. A key given as
    /// `null` clears an optional setting (`retention_days`, `last_region`).
    /// Unknown keys are an error when `strict`, and ignored otherwise (for
    /// reading a settings file written by a newer version).
    pub fn patched(&self, patch: &Value, strict: bool) -> Result<Settings, CoreError> {
        let invalid = |message: String| CoreError::new(ErrorCode::InvalidArgument, message);
        let patch = match patch {
            Value::Null => return Ok(self.clone()),
            Value::Object(map) => map,
            _ => return Err(invalid("settings: expected an object".to_owned())),
        };
        let mut merged = match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map,
            _ => {
                return Err(CoreError::new(
                    ErrorCode::Internal,
                    "settings did not encode",
                ));
            }
        };
        for (key, value) in patch {
            if !Self::KEYS.contains(&key.as_str()) {
                if strict {
                    return Err(invalid(format!("settings: unknown key {key:?}")));
                }
                continue;
            }
            merged.insert(key.clone(), value.clone());
        }
        let settings: Settings = serde_json::from_value(Value::Object(merged))
            .map_err(|e| invalid(format!("settings: {e}")))?;
        settings.validate()?;
        Ok(settings)
    }

    /// Every settings key, in wire order.
    pub const KEYS: &'static [&'static str] = &[
        "primary_shortcut",
        "copy_after_capture",
        "save_after_capture",
        "show_thumbnail",
        "still_format",
        "jpeg_quality",
        "export_dir",
        "library_dir",
        "retention_days",
        "last_region",
    ];

    /// Check the ranges serde cannot express.
    pub fn validate(&self) -> Result<(), CoreError> {
        let invalid = |message: &str| Err(CoreError::new(ErrorCode::InvalidArgument, message));
        if !(1..=100).contains(&self.jpeg_quality) {
            return invalid("settings: jpeg_quality must be 1 to 100");
        }
        if self.primary_shortcut.trim().is_empty() {
            return invalid("settings: primary_shortcut is empty");
        }
        if self.export_dir.is_empty() || self.library_dir.is_empty() {
            return invalid("settings: export_dir and library_dir must not be empty");
        }
        Ok(())
    }
}

/// The state of a macOS privacy permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// The user granted it.
    Granted,
    /// The user refused it, or has not been asked and capture would fail.
    Denied,
    /// It cannot be told without asking.
    Unknown,
}

/// A permission ShowOff can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionKind {
    /// Screen Recording.
    ScreenRecording,
}

/// Reply to `core.info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreInfo {
    /// The core's crate version.
    pub version: String,
    /// [`crate::ABI_VERSION`].
    pub abi: u32,
    /// The data root: settings and the index live here.
    pub data_dir: String,
    /// Where capture bundles live (the current `Settings::library_dir`).
    pub library_dir: String,
}

/// Payload of `permission.request`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRequest {
    /// Which permission to ask for.
    pub kind: PermissionKind,
}

/// Reply to `permission.status` and `permission.request`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionReply {
    /// Screen Recording.
    pub screen_recording: Permission,
}

/// Reply to `capture.content`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContentReply {
    /// Every display.
    pub displays: Vec<Display>,
    /// On-screen layer-0 windows, front to back, excluding ShowOff's own.
    pub windows: Vec<Window>,
}

/// Payload of `capture.snapshot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRequest {
    /// The display to snapshot.
    pub display: u32,
}

/// Reply to `capture.snapshot`. The pixels are fetched with
/// `so_surface_take(surface_token)`, once, within 10 seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotReply {
    /// Names the surface for `so_surface_take`.
    pub surface_token: u64,
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
}

/// Payload of `capture.take`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TakeRequest {
    /// What to capture.
    pub target: Target,
    /// Copy to the clipboard; absent means `Settings::copy_after_capture`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<bool>,
    /// Save as a file; absent means `Settings::save_after_capture`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<bool>,
}

/// Payload of `library.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryListRequest {
    /// Free-text filter over title, app and window title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// Only this kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<CaptureKind>,
    /// Page size.
    pub limit: u32,
    /// Items to skip.
    pub offset: u32,
}

/// Reply to `library.list`: newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryListReply {
    /// This page.
    pub items: Vec<CaptureItem>,
    /// How many items match in all.
    pub total: u32,
}

/// Names a capture. Payload of `library.get`, `library.delete` and
/// `library.reveal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemId {
    /// The library id.
    pub id: String,
}

/// Where an export goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportDestination {
    /// The system clipboard.
    Clipboard,
    /// A file.
    File,
}

/// Payload of `export.run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportRequest {
    /// The capture to export.
    pub id: String,
    /// Where to.
    pub destination: ExportDestination,
    /// File format; absent means `Settings::still_format`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<StillFormat>,
    /// Lossy quality, 1 to 100; absent means `Settings::jpeg_quality`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
    /// The file to write; absent means a generated name in
    /// `Settings::export_dir`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Reply to `export.run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportReply {
    /// The file written, for a file export.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Payload of `ui.request`: one front-end asking another to do something.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiRequest {
    /// For example `overlay.open`, `library.open`, `settings.open`,
    /// `editor.open`.
    pub action: String,
    /// The action's arguments, an object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
}

/// Why the library changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryChange {
    /// A capture was added.
    Added,
    /// A capture was deleted.
    Removed,
    /// A capture's metadata or edits changed.
    Updated,
    /// The index was rebuilt; reload everything.
    Rebuilt,
}

/// The reply to an op that has nothing to say: `{}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Empty {}
