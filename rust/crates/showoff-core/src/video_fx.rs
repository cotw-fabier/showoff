//! The input track turned into what the engine draws (cursor, click rings,
//! keystrokes) and into auto zoom keys, through `showoff-fx`
//! (wave 20261130221546, decisions 5 to 7).
//!
//! The track and the capture geometry are read once per session
//! ([`FxSource::load`]); the layers are computed again whenever the
//! document's cursor settings change ([`Fx::refresh`]).

use std::path::Path;
use std::sync::Arc;

use showoff_annot::{Ease, Rect};
use showoff_fx::{Geometry, Layers, RectPt, RectPx};
use showoff_timeline::{CameraKey, CursorSettings, Effects, VideoDocument, ZoomOptions};

pub use showoff_craft::FxLayers;

/// What the editor says when a recording has no capture geometry.
pub const NO_GEOMETRY_NOTE: &str =
    "This recording has no capture geometry (made before M3), so cursor effects are off.";

/// One recording's input track and geometry, read once.
#[derive(Clone, Default)]
pub(crate) struct FxSource {
    /// Why there are no cursor effects, when there are none.
    note: Option<String>,
    track: Option<Arc<showoff_input::Track>>,
    geometry: Option<Arc<Geometry>>,
}

/// The layers for one set of cursor settings.
#[derive(Clone, Default)]
pub(crate) struct Fx {
    /// What the engine draws.
    pub layers: FxLayers,
    /// Whether the cursor can be drawn from the input track.
    pub available: bool,
    /// Why not.
    pub note: Option<String>,
    /// The settings these layers were made for.
    cursor: Option<CursorSettings>,
    /// `showoff-fx`'s own result, for auto zoom.
    raw: Arc<Layers>,
    source: FxSource,
}

fn fx_settings(cursor: &CursorSettings) -> showoff_fx::CursorSettings {
    showoff_fx::CursorSettings {
        show: cursor.show,
        size: cursor.size,
        smoothing: cursor.smoothing,
        hide_idle_ms: cursor.hide_idle_ms,
        click_rings: cursor.click_rings,
        click_sound: cursor.click_sound,
        keystrokes: cursor.keystrokes,
    }
}

/// `showoff-fx`'s layers in the engine's shapes, the settings applied.
fn engine_layers(raw: &Layers, cursor: &CursorSettings) -> FxLayers {
    let track = &raw.cursor;
    let shown = cursor.show && !track.images.is_empty() && !track.position.is_empty();
    let size = f64::from(track.size.max(0.01));
    FxLayers {
        cursor: shown.then(|| showoff_craft::CursorTrack {
            images: track
                .images
                .iter()
                .map(|image| showoff_craft::CursorImage {
                    id: image.id,
                    png: Arc::new(image.png.clone()),
                    hotspot_px: image.hotspot_px,
                    // fx folds the size into `scale`; the engine wants the
                    // size at scale 1 and the size factor apart.
                    size_px: (
                        f64::from(image.width_px) * image.scale / size,
                        f64::from(image.height_px) * image.scale / size,
                    ),
                })
                .collect(),
            position: track
                .position
                .iter()
                .map(|k| (k.t_us, k.value.0, k.value.1))
                .collect(),
            image: track.image.clone(),
            scale: track.size,
        }),
        clicks: if cursor.click_rings {
            raw.clicks
                .iter()
                .map(|c| showoff_craft::ClickMark {
                    t_us: c.t_us,
                    x: c.x,
                    y: c.y,
                })
                .collect()
        } else {
            Vec::new()
        },
        keystrokes: if cursor.keystrokes {
            raw.keystrokes
                .iter()
                .map(|k| showoff_craft::KeyCaption {
                    t_us: k.t_us,
                    end_us: k.end_us,
                    text: k.text.clone(),
                })
                .collect()
        } else {
            Vec::new()
        },
    }
}

impl FxSource {
    /// Read `input.soit` from the bundle and work out the geometry. A
    /// missing or unreadable track is not an error: the editor works
    /// without cursor effects and says why. `fallback` is the display's
    /// frame in global points, for a display recording made before
    /// geometry was recorded.
    pub fn load(bundle: &Path, video_px: (u32, u32), fallback: Option<RectPt>) -> Self {
        let path = bundle.join(showoff_library::INPUT_FILE);
        if !path.is_file() {
            return Self {
                note: Some("This recording has no input track, so cursor effects are off.".into()),
                ..Self::default()
            };
        }
        let track = match showoff_input::read(&path) {
            Ok(track) => track,
            Err(e) => {
                log::warn!("video: {}: {e}", path.display());
                return Self {
                    note: Some(format!(
                        "The input track could not be read ({e}), so cursor effects are off."
                    )),
                    ..Self::default()
                };
            }
        };
        match showoff_fx::geometry(&track, video_px, fallback) {
            Some(geometry) => Self {
                note: None,
                track: Some(Arc::new(track)),
                geometry: Some(Arc::new(geometry)),
            },
            None => Self {
                note: Some(NO_GEOMETRY_NOTE.to_owned()),
                track: Some(Arc::new(track)),
                geometry: None,
            },
        }
    }

    /// The layers for the document's cursor settings.
    pub fn layers(&self, document: &VideoDocument) -> Fx {
        let cursor = document.cursor;
        let raw = match (&self.track, &self.geometry) {
            (Some(track), Some(geometry)) => {
                showoff_fx::layers(track, geometry, &fx_settings(&cursor))
            }
            _ => Layers::default(),
        };
        Fx {
            layers: engine_layers(&raw, &cursor),
            available: self.geometry.is_some(),
            note: self.note.clone(),
            cursor: Some(cursor),
            raw: Arc::new(raw),
            source: self.clone(),
        }
    }
}

/// A show's live source media ids, in order.
pub(crate) fn live_media(document: &VideoDocument) -> Vec<&str> {
    document
        .media
        .iter()
        .filter(|m| m.angle.is_some())
        .map(|m| m.id.as_str())
        .collect()
}

/// A show's per-source cursor effects (decision 4): each live source's own
/// input track (`sources/<n>/input.soit`), in that source's pixels and
/// source time, with the document's cursor settings. Empty for other
/// documents; a source without a usable track draws no cursor.
pub(crate) fn show_media_fx(bundle: &Path, document: &VideoDocument) -> Vec<(String, FxLayers)> {
    if !document.is_show() {
        return Vec::new();
    }
    document
        .media
        .iter()
        .filter(|m| m.angle.is_some())
        .filter_map(|m| {
            let dir = bundle.join(Path::new(&m.path).parent()?);
            let px = (m.width_px?, m.height_px?);
            let layers = FxSource::load(&dir, px, None).layers(document).layers;
            Some((m.id.clone(), layers))
        })
        .collect()
}

impl Fx {
    /// Recompute if the cursor settings changed. True when they had.
    pub fn refresh(&mut self, document: &VideoDocument) -> bool {
        if self.cursor.as_ref() == Some(&document.cursor) {
            return false;
        }
        *self = self.source.layers(document);
        true
    }
}

fn ease_of(ease: showoff_fx::Ease) -> Ease {
    match ease {
        showoff_fx::Ease::Linear => Ease::Linear,
        showoff_fx::Ease::Hold => Ease::Hold,
        showoff_fx::Ease::EaseIn => Ease::EaseIn,
        showoff_fx::Ease::EaseOut => Ease::EaseOut,
        showoff_fx::Ease::EaseInOut => Ease::EaseInOut,
    }
}

/// `showoff-fx`'s keys in the document's terms. Both give a key the ease
/// that leads *out of* it (the document's refinement 5), so it is copied.
pub(crate) fn document_keys(keys: &[showoff_fx::CameraKey]) -> Vec<CameraKey> {
    keys.iter()
        .map(|key| CameraKey {
            t_us: key.t_us,
            rect: Rect::new(key.rect.x, key.rect.y, key.rect.w, key.rect.h),
            ease: ease_of(key.ease),
            auto: true,
        })
        .collect()
}

impl Effects for Fx {
    fn auto_zoom(
        &self,
        document: &VideoDocument,
        options: &ZoomOptions,
    ) -> Result<Vec<CameraKey>, String> {
        if !self.available {
            return Err(self
                .note
                .clone()
                .unwrap_or_else(|| "auto zoom needs the input track".to_owned()));
        }
        // Clicks and the path do not depend on the look of the cursor.
        let base = document.camera.base;
        let keys = showoff_fx::auto_zoom(
            &self.raw.clicks,
            &self.raw.cursor,
            RectPx {
                x: base.x,
                y: base.y,
                w: base.w,
                h: base.h,
            },
            &showoff_fx::ZoomOptions {
                max_scale: options.max_scale,
                hold_ms: options.hold_ms,
                min_gap_ms: options.min_gap_ms,
            },
        );
        Ok(document_keys(&keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(t_us: i64, ease: showoff_fx::Ease) -> showoff_fx::CameraKey {
        showoff_fx::CameraKey {
            t_us,
            rect: RectPx {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 50.0,
            },
            ease,
            auto: true,
        }
    }

    #[test]
    fn eases_are_copied_as_outgoing() {
        let keys = document_keys(&[
            key(0, showoff_fx::Ease::EaseInOut),
            key(10, showoff_fx::Ease::EaseOut),
            key(20, showoff_fx::Ease::Hold),
        ]);
        let eases: Vec<Ease> = keys.iter().map(|k| k.ease).collect();
        assert_eq!(eases, [Ease::EaseInOut, Ease::EaseOut, Ease::Hold]);
        assert!(keys.iter().all(|k| k.auto));
        assert_eq!(keys[1].rect, Rect::new(0.0, 0.0, 100.0, 50.0));
    }

    #[test]
    fn a_bundle_without_a_track_has_no_cursor_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let source = FxSource::load(dir.path(), (1920, 1080), None);
        let document = VideoDocument::new_for_recording(
            showoff_timeline::Media::recording("recording.mp4", 1_000_000, 1920, 1080, true, false),
            showoff_timeline::RecordingTracks::default(),
            CursorSettings::default(),
        );
        let fx = source.layers(&document);
        assert!(!fx.available);
        assert!(fx.note.unwrap().contains("no input track"));
        assert_eq!(fx.layers, FxLayers::default());
    }
}
