//! The document's data: media, tracks, clips, camera, output, cursor,
//! markers.

use serde::{Deserialize, Serialize};
use showoff_annot::{Ease, Rect};

/// Identifies a clip. Shares one counter with tracks, link groups and
/// annotations ([`VideoDocument::next_id`](crate::VideoDocument::next_id)).
pub type ClipId = u64;
/// Identifies a track.
pub type TrackId = u64;

/// Shortest clip a trim or split leaves, timeline microseconds.
pub const MIN_CLIP_US: i64 = 1_000;
/// Slowest clip speed.
pub const MIN_SPEED: f64 = 0.25;
/// Fastest clip speed.
pub const MAX_SPEED: f64 = 4.0;
/// Quietest track or clip gain, dB.
pub const MIN_GAIN_DB: f32 = -60.0;
/// Loudest track or clip gain, dB.
pub const MAX_GAIN_DB: f32 = 24.0;
/// Largest output side, pixels.
pub const MAX_OUTPUT_PX: u32 = 8192;
/// Smallest output side, pixels.
pub const MIN_OUTPUT_PX: u32 = 16;

/// What a media file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    /// A video file (with or without audio).
    Video,
    /// A still image (M4).
    Image,
    /// An audio file (M4).
    Audio,
}

/// A stream inside a media file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamKind {
    /// Pictures.
    Video,
    /// Sound.
    Audio,
}

/// What an audio stream or track carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioRole {
    /// System audio.
    System,
    /// The microphone.
    Mic,
    /// Narration recorded in the editor (voiceover takes, narration
    /// passes).
    Voice,
}

/// One stream of a media file. JSON:
/// `{"index":1,"kind":"audio","role":"system","channels":2}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stream {
    /// The stream's index in the container.
    pub index: u32,
    /// Pictures or sound.
    pub kind: StreamKind,
    /// For audio recorded by ShowOff: system or mic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<AudioRole>,
    /// Audio channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u32>,
}

/// A file the timeline plays from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Media {
    /// Unique among the document's media.
    pub id: String,
    /// Bundle-relative path, or absolute for M4 imports.
    pub path: String,
    /// What the file holds.
    pub kind: MediaKind,
    /// Length of the file, microseconds (0 for an image).
    pub duration_us: i64,
    /// Picture width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_px: Option<u32>,
    /// Picture height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_px: Option<u32>,
    /// The file's streams.
    #[serde(default)]
    pub streams: Vec<Stream>,
    /// A revisit: the media entry (itself not an instance) whose file this
    /// one shows again, with annotations of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_of: Option<String>,
    /// The file's name before it was imported (display only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_name: Option<String>,
    /// Shows: the show time of this media's source time 0 (a live source's
    /// first frame; a clip visit's placement). Absent: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_offset_us: Option<i64>,
    /// Shows: the angle this live source is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<String>,
}

/// The media id [`Media::recording`] gives the recording.
pub const RECORDING_MEDIA_ID: &str = "recording";

impl Media {
    /// A ShowOff recording, in M2's track order: video at index 0, then
    /// system audio (stereo) if it was recorded, then the mic (mono).
    pub fn recording(
        path: &str,
        duration_us: i64,
        width_px: u32,
        height_px: u32,
        system_audio: bool,
        mic: bool,
    ) -> Media {
        let mut streams = vec![Stream {
            index: 0,
            kind: StreamKind::Video,
            role: None,
            channels: None,
        }];
        let mut next = 1;
        for (on, role, channels) in [
            (system_audio, AudioRole::System, 2),
            (mic, AudioRole::Mic, 1),
        ] {
            if on {
                streams.push(Stream {
                    index: next,
                    kind: StreamKind::Audio,
                    role: Some(role),
                    channels: Some(channels),
                });
                next += 1;
            }
        }
        Media {
            id: RECORDING_MEDIA_ID.into(),
            path: path.into(),
            kind: MediaKind::Video,
            duration_us: duration_us.max(0),
            width_px: Some(width_px),
            height_px: Some(height_px),
            streams,
            instance_of: None,
            original_name: None,
            show_offset_us: None,
            angle: None,
        }
    }

    /// A still image (an imported picture or a screenshot) as a slide.
    pub fn image(id: &str, path: &str, width_px: u32, height_px: u32) -> Media {
        Media {
            id: id.into(),
            path: path.into(),
            kind: MediaKind::Image,
            duration_us: 0,
            width_px: Some(width_px),
            height_px: Some(height_px),
            streams: vec![],
            instance_of: None,
            original_name: None,
            show_offset_us: None,
            angle: None,
        }
    }

    /// A video file: stream 0 the picture, then one audio stream per entry
    /// of `audio_channels` (no role), in order.
    pub fn video(
        id: &str,
        path: &str,
        duration_us: i64,
        width_px: u32,
        height_px: u32,
        audio_channels: &[u32],
    ) -> Media {
        let mut streams = vec![Stream {
            index: 0,
            kind: StreamKind::Video,
            role: None,
            channels: None,
        }];
        for (i, &ch) in audio_channels.iter().enumerate() {
            streams.push(Stream {
                index: i as u32 + 1,
                kind: StreamKind::Audio,
                role: None,
                channels: Some(ch),
            });
        }
        Media {
            id: id.into(),
            path: path.into(),
            kind: MediaKind::Video,
            duration_us: duration_us.max(0),
            width_px: Some(width_px),
            height_px: Some(height_px),
            streams,
            instance_of: None,
            original_name: None,
            show_offset_us: None,
            angle: None,
        }
    }

    /// A voice take: an audio file with one mono stream (index 0, role
    /// voice).
    pub fn voice(id: &str, path: &str, duration_us: i64) -> Media {
        Media {
            id: id.into(),
            path: path.into(),
            kind: MediaKind::Audio,
            duration_us: duration_us.max(0),
            width_px: None,
            height_px: None,
            streams: vec![Stream {
                index: 0,
                kind: StreamKind::Audio,
                role: Some(AudioRole::Voice),
                channels: Some(1),
            }],
            instance_of: None,
            original_name: None,
            show_offset_us: None,
            angle: None,
        }
    }

    /// The id of the media whose file this is: `instance_of`, or its own.
    pub fn root(&self) -> &str {
        self.instance_of.as_deref().unwrap_or(&self.id)
    }

    /// [`show_offset_us`](Self::show_offset_us), 0 when absent.
    pub fn show_offset(&self) -> i64 {
        self.show_offset_us.unwrap_or(0)
    }

    /// The audio streams, in container order.
    pub fn audio_streams(&self) -> impl Iterator<Item = &Stream> {
        self.streams.iter().filter(|s| s.kind == StreamKind::Audio)
    }

    /// The stream with this container index.
    pub fn stream(&self, index: u32) -> Option<&Stream> {
        self.streams.iter().find(|s| s.index == index)
    }
}

/// Pictures or sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    /// Pictures. Video tracks come first, top to bottom.
    Video,
    /// Sound.
    Audio,
}

/// A lane of clips. Clips are sorted by start and never overlap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Unique in the document.
    pub id: TrackId,
    /// Pictures or sound.
    pub kind: TrackKind,
    /// Audio from a recording: system or mic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<AudioRole>,
    /// Silenced.
    #[serde(default)]
    pub muted: bool,
    /// Track gain, dB.
    #[serde(default)]
    pub gain_db: f32,
    /// The clips, sorted by `start_us`.
    #[serde(default)]
    pub clips: Vec<Clip>,
}

impl Track {
    /// Index of the clip with this id.
    pub fn index_of(&self, id: ClipId) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }

    /// The clip under timeline time `t_us`.
    pub fn clip_at(&self, t_us: i64) -> Option<&Clip> {
        self.clips.iter().find(|c| c.contains(t_us))
    }

    /// End of the last clip, or 0.
    pub fn end_us(&self) -> i64 {
        self.clips.iter().map(Clip::end_us).max().unwrap_or(0)
    }
}

fn one() -> f64 {
    1.0
}

/// A piece of a media file placed on a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    /// Unique in the document.
    pub id: ClipId,
    /// The media id.
    pub media: String,
    /// For audio: the container stream it plays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<u32>,
    /// Timeline position of its first frame.
    pub start_us: i64,
    /// Source time of its first frame.
    pub source_in_us: i64,
    /// Source time it ends at (exclusive).
    pub source_out_us: i64,
    /// Playback speed, 0.25 to 4.
    #[serde(default = "one")]
    pub speed: f64,
    /// Clip gain, dB.
    #[serde(default)]
    pub gain_db: f32,
    /// Clips with the same link move together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<u64>,
    /// Speaker notes (a storyboard slide's); never rendered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Crop the picture to fill the frame instead of fitting it inside.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fill: bool,
    /// Show the media's last frame for the clip's length (a video clip slide
    /// shown longer than it plays). The source range is free, like an
    /// image's: source time runs on through the hold.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
    /// Shows: the plan scene this program clip shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
}

/// Slack for float noise in `floor` of a length.
const EPS: f64 = 1e-9;

/// Timeline length of `source_us` of source played at `speed`:
/// `floor(source_us / speed)`. Floor, so that two parts of a split never add
/// up to more than the whole.
pub fn timeline_len(source_us: i64, speed: f64) -> i64 {
    ((source_us as f64) / speed + EPS).floor() as i64
}

impl Clip {
    /// A clip at speed 1 with no gain, link, notes, fill, hold or scene.
    pub fn new(
        id: ClipId,
        media: &str,
        stream: Option<u32>,
        start_us: i64,
        source_in_us: i64,
        source_out_us: i64,
    ) -> Clip {
        Clip {
            id,
            media: media.into(),
            stream,
            start_us,
            source_in_us,
            source_out_us,
            speed: 1.0,
            gain_db: 0.0,
            link: None,
            notes: None,
            fill: false,
            hold: false,
            scene: None,
        }
    }

    /// Length on the timeline: `floor((source_out - source_in) / speed)`.
    pub fn len_us(&self) -> i64 {
        timeline_len(self.source_out_us - self.source_in_us, self.speed)
    }

    /// Timeline end (exclusive).
    pub fn end_us(&self) -> i64 {
        self.start_us + self.len_us()
    }

    /// Whether timeline time `t_us` is inside it: `start <= t < end`.
    pub fn contains(&self, t_us: i64) -> bool {
        t_us >= self.start_us && t_us < self.end_us()
    }

    /// Source time played at timeline time `t_us` (not clamped):
    /// `source_in + round((t - start) * speed)`.
    pub fn source_at(&self, t_us: i64) -> i64 {
        self.source_in_us + ((t_us - self.start_us) as f64 * self.speed).round() as i64
    }

    /// Timeline time that plays source time `source_us`, or `None` when the
    /// clip does not hold it (`[source_in, source_out)`, and within the
    /// clip's timeline length).
    pub fn timeline_at(&self, source_us: i64) -> Option<i64> {
        if source_us < self.source_in_us || source_us >= self.source_out_us {
            return None;
        }
        let t =
            self.start_us + ((source_us - self.source_in_us) as f64 / self.speed).round() as i64;
        (t < self.end_us()).then_some(t)
    }
}

/// One camera keyframe: the view at a source time. JSON:
/// `{"t_us":2000000,"rect":{...},"ease":"ease_in_out","auto":false}`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CameraKey {
    /// Primary recording source time, microseconds (timeline time in a
    /// storyboard).
    pub t_us: i64,
    /// The view: a rectangle of the output's aspect, source pixels.
    pub rect: Rect,
    /// How the view moves on to the next key.
    #[serde(default)]
    pub ease: Ease,
    /// Made by auto zoom; regenerating replaces only these.
    #[serde(default)]
    pub auto: bool,
}

/// Crop and zoom.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    /// The static crop, whole source pixels inside the frame.
    pub base: Rect,
    /// Keyframed views, sorted by time. None: `base` throughout.
    #[serde(default)]
    pub keys: Vec<CameraKey>,
}

/// Pixel size of the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    /// Width, even.
    pub width_px: u32,
    /// Height, even.
    pub height_px: u32,
}

impl Output {
    /// Width over height.
    pub fn aspect(&self) -> f64 {
        f64::from(self.width_px.max(1)) / f64::from(self.height_px.max(1))
    }
}

fn default_size() -> f32 {
    1.0
}

fn default_smoothing() -> f32 {
    0.5
}

fn yes() -> bool {
    true
}

/// How the cursor from the input track is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CursorSettings {
    /// Draw the cursor at all.
    #[serde(default = "yes")]
    pub show: bool,
    /// Size factor, 0.5 to 3.
    #[serde(default = "default_size")]
    pub size: f32,
    /// Path smoothing, 0 (raw) to 1.
    #[serde(default = "default_smoothing")]
    pub smoothing: f32,
    /// Hide after this long without movement; `None`: never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_idle_ms: Option<u32>,
    /// Rings on clicks.
    #[serde(default = "yes")]
    pub click_rings: bool,
    /// A sound on clicks.
    #[serde(default)]
    pub click_sound: bool,
    /// Show keystrokes (only when they were recorded).
    #[serde(default)]
    pub keystrokes: bool,
}

impl Default for CursorSettings {
    fn default() -> Self {
        Self {
            show: true,
            size: 1.0,
            smoothing: 0.5,
            hide_idle_ms: None,
            click_rings: true,
            click_sound: false,
            keystrokes: false,
        }
    }
}

/// A marker in the primary recording's source time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    /// Source time, microseconds.
    pub t_us: i64,
    /// Optional text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

fn default_max_scale() -> f64 {
    2.0
}

fn default_hold_ms() -> u32 {
    1500
}

fn default_min_gap_ms() -> u32 {
    1000
}

/// Auto zoom options (the generator is `showoff-fx`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ZoomOptions {
    /// Never zoom in further than this (view at least 1 / max_scale of the
    /// base).
    #[serde(default = "default_max_scale")]
    pub max_scale: f64,
    /// How long to stay zoomed after the last click of a cluster.
    #[serde(default = "default_hold_ms")]
    pub hold_ms: u32,
    /// Clusters closer than this are merged.
    #[serde(default = "default_min_gap_ms")]
    pub min_gap_ms: u32,
}

impl Default for ZoomOptions {
    fn default() -> Self {
        Self {
            max_scale: default_max_scale(),
            hold_ms: default_hold_ms(),
            min_gap_ms: default_min_gap_ms(),
        }
    }
}

/// What [`VideoDocument::new_for_recording`](crate::VideoDocument::new_for_recording)
/// needs besides the media and cursor defaults.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RecordingTracks {
    /// Pixels per point of the captured display (for the annotations'
    /// base; geometry is in pixels regardless). 0 or less is taken as 1.
    pub scale: f64,
    /// Marker times, source microseconds.
    pub markers_us: Vec<i64>,
}
