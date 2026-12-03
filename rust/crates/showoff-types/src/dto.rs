//! The data shapes of the contract (`docs/notes/WAVE_20261130153507.md`).
//!
//! Field names are the wire names. Rects are in points; pixel sizes are
//! integers named `width_px` and `height_px`; times are `…_unix_ms`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{CoreError, ErrorCode, RecordCodec, RecordedTracks};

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
    /// A recording, or an imported video.
    Video,
    /// A storyboard: slides in a video document (M4).
    Storyboard,
    /// A live show: a plan of scenes and, once recorded, a video document
    /// (M5).
    Show,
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
    /// A file imported from disk (`original_name` names it).
    Import,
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
    /// The imported file's name (no directory), for an import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_name: Option<String>,
}

/// One capture in the library.
///
/// For a video, `media_path` and `source_path` are `recording.mp4`,
/// `thumb_path` the thumbnail, and `width_px` / `height_px` the video's
/// pixel size.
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
    /// A video's length in milliseconds. Absent for stills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Whether this is a recording finished by crash recovery that the user
    /// has not acknowledged yet (`library.ack_recovered`). False for stills.
    #[serde(default)]
    pub recovered: bool,
    /// Which tracks a video holds. Absent for stills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<RecordedTracks>,
    /// A video's markers, in video time in milliseconds. Absent for stills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<Vec<u64>>,
    /// When the capture's edit document last changed (autosave or close),
    /// milliseconds since the Unix epoch. Absent when never edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_unix_ms: Option<u64>,
    /// The latest export of an edited video. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported_path: Option<String>,
    /// When that export finished, milliseconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported_unix_ms: Option<u64>,
    /// A storyboard's number of slides. Absent for other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slides: Option<u32>,
    /// A show's number of scenes. Absent for other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenes: Option<u32>,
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
    /// Open a new screenshot in the editor (`ui.requested editor.open`)
    /// instead of showing the thumbnail. `TakeRequest::edit` overrides it.
    pub open_editor_after_still: bool,
    /// Open a new recording in the editor instead of showing the thumbnail.
    /// `RecordStartRequest::edit` overrides it.
    pub open_editor_after_recording: bool,
    /// The format of saved stills.
    pub still_format: StillFormat,
    /// JPEG (and lossy WebP) quality, 1 to 100.
    pub jpeg_quality: u8,
    /// Delay before a screenshot is taken, in seconds: 0, 3, 5 or 10. The
    /// front-end counts down; the core only stores it.
    pub still_delay_s: u32,
    /// Show the system pointer in screenshots. `TakeRequest::cursor`
    /// overrides it.
    pub still_cursor: bool,
    /// Put the text read from a screenshot on the clipboard in place of the
    /// picture (when text is found). `TakeRequest::copy_text` overrides it.
    pub still_copy_text: bool,
    /// Where saved exports go.
    pub export_dir: String,
    /// Where capture bundles live.
    pub library_dir: String,
    /// Delete captures older than this many days; `null` keeps them.
    pub retention_days: Option<u32>,
    /// The video codec of recordings.
    pub record_codec: RecordCodec,
    /// Recording frame rate: 30 or 60.
    pub record_fps: u32,
    /// Record the microphone.
    pub record_mic: bool,
    /// The microphone (an [`crate::AudioDevice`] id); `null` follows the
    /// system default.
    pub record_mic_device: Option<String>,
    /// Record system audio.
    pub record_system_audio: bool,
    /// Countdown before a recording starts, in seconds: 0, 3, 5 or 10.
    pub record_countdown_s: u32,
    /// Put clicks and scrolls in the input track (needs Input Monitoring).
    pub record_clicks: bool,
    /// Put key presses in the input track, for keystroke display.
    pub record_keys: bool,
    /// Draw the pointer in a new recording's edit. The pointer's position is
    /// recorded either way; `RecordStartRequest::cursor` overrides it.
    pub record_cursor: bool,
    /// Global shortcut that stops a recording; `null` is unbound.
    pub shortcut_record_stop: Option<String>,
    /// Global shortcut that pauses and resumes a recording; `null` is
    /// unbound.
    pub shortcut_record_pause: Option<String>,
    /// Global shortcut that drops a marker; `null` is unbound.
    pub shortcut_record_marker: Option<String>,
    /// Global shortcut that opens the capture overlay in Screenshot; `null`
    /// is unbound.
    pub shortcut_screenshot_open: Option<String>,
    /// Global shortcut that opens the capture overlay in Video; `null` is
    /// unbound.
    pub shortcut_record_open: Option<String>,
    /// Global shortcut that opens the capture overlay in Text (copy the text
    /// on screen); `null` is unbound.
    pub shortcut_text_open: Option<String>,
    /// The video editor's cursor size for a new edit, 0.5 to 3.
    pub editor_cursor_size: f32,
    /// The video editor's cursor smoothing for a new edit, 0 to 1.
    pub editor_cursor_smoothing: f32,
    /// Click rings on for a new edit.
    pub editor_click_rings: bool,
    /// Hide an idle cursor in a new edit.
    pub editor_hide_idle_cursor: bool,
    /// The export preset used when none is named (an [`crate::ExportPreset`]
    /// id).
    pub export_preset: String,
    /// How long an image slide lasts when added to a storyboard, in ms.
    pub slide_image_ms: u32,
    /// Voiceover pre-roll: how much of the program plays before the take
    /// starts, in ms.
    pub voice_preroll_ms: u32,
    /// Mute the voice track while recording a voiceover take.
    pub voice_mute_track: bool,
    /// The display the presenter fills; `null` is the display the library
    /// is on.
    pub narrate_display: Option<u32>,
    /// The display the show's stage fills; `null` is the display the
    /// library is on.
    pub show_stage_display: Option<u32>,
    /// Frame rate of each live source in a show.
    pub show_source_fps: u32,
    /// Countdown before a show goes live, in seconds.
    pub show_countdown_s: u32,
    /// Modifiers of the global show shortcuts (with `1`–`9`, `→`, `←`, `P`,
    /// `S`), for example `ctrl+alt`.
    pub show_hotkey_mods: String,
    /// The global shortcut that toggles live annotation's drawing mode,
    /// registered at launch and always held.
    pub live_draw_shortcut: String,
    /// Whether live strokes fade by themselves.
    pub live_fade: bool,
    /// A fading stroke stays fully opaque this long, ms (100 to 60000).
    pub live_fade_hold_ms: u32,
    /// Then fades out over this long, ms (0 to 10000).
    pub live_fade_out_ms: u32,
    /// Live annotation's starting colour.
    pub live_color: showoff_annot::Color,
    /// Live annotation's starting stroke width, points (1 to 64).
    pub live_width: f64,
    /// The zoom lens's magnification, 1.5 to 4.
    pub live_lens_zoom: f64,
    /// The zoom lens's diameter, points (80 to 800).
    pub live_lens_size: u32,
    /// The spotlight pointer's diameter, points (40 to 1000).
    pub live_spotlight_size: u32,
    /// Keep live strokes as annotations of a running recording or show.
    pub live_keep_in_recording: bool,
    /// The last region captured, for "last region again".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_region: Option<DisplayRegion>,
}

impl Settings {
    /// The settings a fresh install starts with (M1a decisions 3 and 4, the M2
    /// and M3 contracts).
    /// The two directories depend on the data root, so the caller gives them.
    pub fn defaults(export_dir: impl Into<String>, library_dir: impl Into<String>) -> Self {
        Self {
            primary_shortcut: "cmd+shift+2".to_owned(),
            copy_after_capture: true,
            save_after_capture: false,
            show_thumbnail: true,
            open_editor_after_still: false,
            open_editor_after_recording: false,
            still_format: StillFormat::Png,
            jpeg_quality: 90,
            still_delay_s: 0,
            still_cursor: false,
            still_copy_text: false,
            export_dir: export_dir.into(),
            library_dir: library_dir.into(),
            retention_days: None,
            record_codec: RecordCodec::Hevc,
            record_fps: 60,
            record_mic: false,
            record_mic_device: None,
            record_system_audio: true,
            record_countdown_s: 0,
            record_clicks: true,
            record_keys: false,
            record_cursor: true,
            shortcut_record_stop: None,
            shortcut_record_pause: None,
            shortcut_record_marker: None,
            shortcut_screenshot_open: None,
            shortcut_record_open: None,
            shortcut_text_open: None,
            editor_cursor_size: 1.0,
            editor_cursor_smoothing: 0.5,
            editor_click_rings: true,
            editor_hide_idle_cursor: false,
            export_preset: crate::ExportPreset::DEFAULT_ID.to_owned(),
            slide_image_ms: 5000,
            voice_preroll_ms: 2000,
            voice_mute_track: true,
            narrate_display: None,
            show_stage_display: None,
            show_source_fps: 60,
            show_countdown_s: 3,
            show_hotkey_mods: "ctrl+alt".to_owned(),
            live_draw_shortcut: "ctrl+alt+a".to_owned(),
            live_fade: false,
            live_fade_hold_ms: 2500,
            live_fade_out_ms: 500,
            live_color: showoff_annot::Color::RED,
            live_width: 6.0,
            live_lens_zoom: 2.0,
            live_lens_size: 280,
            live_spotlight_size: 220,
            live_keep_in_recording: true,
            last_region: None,
        }
    }

    /// These settings with the keys of `patch` replaced (`settings.set`).
    ///
    /// `patch` is a JSON object, or `null` for no change. A key given as
    /// `null` clears an optional setting (`retention_days`, `last_region`,
    /// `record_mic_device`, `narrate_display`, `show_stage_display`, the
    /// optional `shortcut_…` keys).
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
        "open_editor_after_still",
        "open_editor_after_recording",
        "still_format",
        "jpeg_quality",
        "still_delay_s",
        "still_cursor",
        "still_copy_text",
        "export_dir",
        "library_dir",
        "retention_days",
        "record_codec",
        "record_fps",
        "record_mic",
        "record_mic_device",
        "record_system_audio",
        "record_countdown_s",
        "record_clicks",
        "record_keys",
        "record_cursor",
        "shortcut_record_stop",
        "shortcut_record_pause",
        "shortcut_record_marker",
        "shortcut_screenshot_open",
        "shortcut_record_open",
        "shortcut_text_open",
        "editor_cursor_size",
        "editor_cursor_smoothing",
        "editor_click_rings",
        "editor_hide_idle_cursor",
        "export_preset",
        "slide_image_ms",
        "voice_preroll_ms",
        "voice_mute_track",
        "narrate_display",
        "show_stage_display",
        "show_source_fps",
        "show_countdown_s",
        "show_hotkey_mods",
        "live_draw_shortcut",
        "live_fade",
        "live_fade_hold_ms",
        "live_fade_out_ms",
        "live_color",
        "live_width",
        "live_lens_zoom",
        "live_lens_size",
        "live_spotlight_size",
        "live_keep_in_recording",
        "last_region",
    ];

    /// The optional global shortcuts, by settings key: the recording
    /// controls and the three that open the overlay in one kind.
    pub fn record_shortcuts(&self) -> [(&'static str, Option<&str>); 6] {
        [
            ("shortcut_record_stop", self.shortcut_record_stop.as_deref()),
            (
                "shortcut_record_pause",
                self.shortcut_record_pause.as_deref(),
            ),
            (
                "shortcut_record_marker",
                self.shortcut_record_marker.as_deref(),
            ),
            (
                "shortcut_screenshot_open",
                self.shortcut_screenshot_open.as_deref(),
            ),
            ("shortcut_record_open", self.shortcut_record_open.as_deref()),
            ("shortcut_text_open", self.shortcut_text_open.as_deref()),
        ]
    }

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
        if !matches!(self.record_fps, 30 | 60) {
            return invalid("settings: record_fps must be 30 or 60");
        }
        if !matches!(self.record_countdown_s, 0 | 3 | 5 | 10) {
            return invalid("settings: record_countdown_s must be 0, 3, 5 or 10");
        }
        if !matches!(self.still_delay_s, 0 | 3 | 5 | 10) {
            return invalid("settings: still_delay_s must be 0, 3, 5 or 10");
        }
        if self
            .record_mic_device
            .as_deref()
            .is_some_and(|device| device.is_empty())
        {
            return invalid("settings: record_mic_device is empty (use null for the default)");
        }
        if !(0.5..=3.0).contains(&self.editor_cursor_size) {
            return invalid("settings: editor_cursor_size must be 0.5 to 3");
        }
        if !(0.0..=1.0).contains(&self.editor_cursor_smoothing) {
            return invalid("settings: editor_cursor_smoothing must be 0 to 1");
        }
        if self.export_preset.trim().is_empty() {
            return invalid("settings: export_preset is empty");
        }
        if !(100..=600_000).contains(&self.slide_image_ms) {
            return invalid("settings: slide_image_ms must be 100 to 600000");
        }
        if self.voice_preroll_ms > 10_000 {
            return invalid("settings: voice_preroll_ms must be 0 to 10000");
        }
        if !(1..=60).contains(&self.show_source_fps) {
            return invalid("settings: show_source_fps must be 1 to 60");
        }
        if self.show_countdown_s > 10 {
            return invalid("settings: show_countdown_s must be 0 to 10");
        }
        if !valid_modifiers(&self.show_hotkey_mods) {
            return invalid(
                "settings: show_hotkey_mods must be modifiers joined by +, for example ctrl+alt",
            );
        }
        if self.live_draw_shortcut.trim().is_empty() {
            return invalid("settings: live_draw_shortcut is empty");
        }
        if !(100..=60_000).contains(&self.live_fade_hold_ms) {
            return invalid("settings: live_fade_hold_ms must be 100 to 60000");
        }
        if self.live_fade_out_ms > 10_000 {
            return invalid("settings: live_fade_out_ms must be 0 to 10000");
        }
        if !(1.0..=64.0).contains(&self.live_width) {
            return invalid("settings: live_width must be 1 to 64");
        }
        if !(1.5..=4.0).contains(&self.live_lens_zoom) {
            return invalid("settings: live_lens_zoom must be 1.5 to 4");
        }
        if !(80..=800).contains(&self.live_lens_size) {
            return invalid("settings: live_lens_size must be 80 to 800");
        }
        if !(40..=1000).contains(&self.live_spotlight_size) {
            return invalid("settings: live_spotlight_size must be 40 to 1000");
        }
        for (key, shortcut) in self.record_shortcuts() {
            if shortcut.is_some_and(|s| s.trim().is_empty()) {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("settings: {key} is empty (use null to unbind)"),
                ));
            }
        }
        Ok(())
    }
}

/// Whether `mods` is one or more modifier names joined by `+` (the
/// `show_hotkey_mods` setting).
fn valid_modifiers(mods: &str) -> bool {
    const NAMES: &[&str] = &[
        "ctrl", "control", "alt", "option", "opt", "shift", "cmd", "command", "super", "meta",
    ];
    !mods.trim().is_empty()
        && mods
            .split('+')
            .all(|name| NAMES.contains(&name.trim().to_ascii_lowercase().as_str()))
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
    /// Microphone.
    Microphone,
    /// Input Monitoring (clicks, scrolls and keys in the input track).
    InputMonitoring,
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
    /// Microphone.
    pub microphone: Permission,
    /// Input Monitoring.
    pub input_monitoring: Permission,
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
    /// Show the system pointer in the picture; absent means
    /// `Settings::still_cursor`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<bool>,
    /// Open it in the editor (`ui.requested editor.open`); absent means
    /// `Settings::open_editor_after_still`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<bool>,
    /// Read the text in the picture and put it on the clipboard in place of
    /// the picture; when none is found, `copy` applies as usual. Absent
    /// means `Settings::still_copy_text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_text: Option<bool>,
}

/// Payload of `capture.text`: exactly one of `target` (a fresh capture,
/// not kept: nothing is added to the library and no file is saved) and
/// `id` (a still in the library; its current picture is read).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureTextRequest {
    /// What to capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    /// A still in the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Put the text on the clipboard when some is found. Default true.
    #[serde(default = "yes")]
    pub copy: bool,
}

fn yes() -> bool {
    true
}

/// One line of recognised text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextLine {
    /// The text.
    pub text: String,
    /// Where it is, as fractions of the picture's width and height, origin
    /// at the top left.
    #[serde(rename = "box")]
    pub bounds: Rect,
    /// The engine's confidence, 0 to 1.
    pub confidence: f32,
}

/// Reply to `capture.text`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureTextReply {
    /// Every line's text, top to bottom then left to right, joined with
    /// `\n`; empty when none was found.
    pub text: String,
    /// The lines, in the same order.
    pub lines: Vec<TextLine>,
    /// Whether `text` was put on the clipboard (never when it is empty).
    pub copied: bool,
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

/// Names a capture. Payload of `library.get`, `library.delete`,
/// `library.reveal`, `library.open` and `library.ack_recovered`.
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

/// Payload of `export.run`. For a video, `clipboard` puts the file on the
/// pasteboard and `file` copies the MP4; `format` and `quality` are ignored.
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
    /// `editor.open`, `export.queue`, `narrate.open`, `import.pick`,
    /// `show.open`, `show.stage`.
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
    /// An unfinished recording was finished by crash recovery.
    Recovered,
    /// A show was recorded (`show.stop`, or a crashed show recovered).
    ShowRecorded,
    /// An edited video was exported (`exported_path` changed).
    Exported,
    /// A file was imported from disk (`library.import`).
    Imported,
}

/// The reply to an op that has nothing to say: `{}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Empty {}
