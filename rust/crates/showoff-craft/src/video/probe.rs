//! What a media file holds, read from its container (headers and index),
//! without decoding its frames: for importing long videos.

use std::path::Path;

use filmcraft_engine::Session;

use crate::error::CraftError;

/// What [`probe_media`] found in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaProbe {
    /// The kind of media.
    pub kind: ProbeKind,
    /// Length, microseconds (0 for a still image).
    pub duration_us: i64,
    /// Picture size, pixels (absent for audio only).
    pub width_px: Option<u32>,
    /// Picture height, pixels.
    pub height_px: Option<u32>,
    /// Frame rate as a fraction (videos).
    pub fps: Option<(i64, i64)>,
    /// Video codec as the engine names it (for example `"H.264 (Baseline)"`).
    pub video_codec: Option<String>,
    /// Channels of every audio stream, in file order.
    pub audio_channels: Vec<u32>,
    /// Container name as the engine reports it.
    pub container: String,
}

/// Kinds of media a probe tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeKind {
    /// Pictures with or without sound.
    Video,
    /// Sound only.
    Audio,
    /// A still image.
    Image,
    /// Something else the engine opens (an image sequence, a generator).
    Other,
}

/// Read `path`'s duration, size, frame rate and streams from its container
/// without decoding every frame. Fails with [`CraftError::Media`] for a file
/// the engine cannot open.
pub fn probe_media(path: &Path) -> Result<MediaProbe, CraftError> {
    crate::platform::register();
    let p = path
        .to_str()
        .ok_or_else(|| CraftError::Media(format!("{} is not UTF-8", path.display())))?;
    let session = Session::default();
    let source = session
        .media
        .probe_file(p, &*session.services)
        .map_err(|e| CraftError::Media(format!("{}: {e}", path.display())))?;
    let info = source.info();
    let kind = match info.kind {
        filmcraft_media::MediaKind::Movie if info.video.is_some() => ProbeKind::Video,
        filmcraft_media::MediaKind::Movie | filmcraft_media::MediaKind::AudioOnly => {
            ProbeKind::Audio
        }
        filmcraft_media::MediaKind::Still => ProbeKind::Image,
        _ => ProbeKind::Other,
    };
    let duration_us = if kind == ProbeKind::Image {
        0
    } else {
        info.duration.0 / super::time::TICKS_PER_US
    };
    let v = info.video.as_ref();
    Ok(MediaProbe {
        kind,
        duration_us,
        width_px: v.map(|v| v.width),
        height_px: v.map(|v| v.height),
        fps: v
            .map(|v| (v.frame_rate.num, v.frame_rate.den))
            .filter(|f| f.0 > 0 && f.1 > 0 && kind == ProbeKind::Video),
        video_codec: v
            .filter(|_| kind == ProbeKind::Video)
            .map(|v| v.codec.clone()),
        audio_channels: info.audio_streams.iter().map(|a| a.channels).collect(),
        container: info.container.clone(),
    })
}
