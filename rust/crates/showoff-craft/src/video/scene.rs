//! What the engine sequence of a video document holds, worked out from the
//! document and the fx layers without touching the engine. `VideoProject`
//! turns a [`Scene`] into tracks and clips, and compares the scene of each
//! sync with the last one to rebuild only the tracks that changed.
//!
//! Layout of the engine sequence, video tracks bottom to top:
//!
//! 0. a storyboard's background, a colour matte under everything;
//! 1. the document's video tracks (its first video track is the top one);
//! 2. [`Scene::under`]: cursor images, click ring lanes, blur, pixelate and
//!    spotlight areas, drawings, in that order;
//! 3. the camera, an adjustment layer with a Transform, when the view is
//!    not the whole frame at every moment;
//! 4. [`Scene::over`]: keystroke captions, fixed to the frame;
//! 5. one empty track the adapter builds templates on.
//!
//! Every unit of 2 to 4 is laid over each run ([`Segment`]) of the media
//! it belongs to (an annotation's own media, the primary recording for the
//! cursor and keystrokes) that its visible span reaches, with the run's
//! source in point and speed, so its keyframes (in source time, as the
//! engine stores them) stay on the content through every timeline edit. A
//! storyboard's camera is laid over one run of the whole timeline (its
//! keys are in timeline time).

use std::sync::Arc;

use showoff_annot::Rect;
use showoff_annot::lower::{Drawing, Hole};

use super::time::Segment;

/// The whole engine sequence of a document.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scene {
    /// Sequence frame in pixels. The primary recording is drawn at its own
    /// pixel size, moved by `offset`.
    pub frame: (u32, u32),
    /// Sequence frame rate as a fraction.
    pub fps: (i64, i64),
    /// A storyboard's background colour (under every slide), with the
    /// length it covers.
    pub background: Option<([u8; 3], i64)>,
    /// Media files: id, absolute path.
    pub media: Vec<(String, std::path::PathBuf)>,
    /// Video tracks, bottom first.
    pub video: Vec<Vec<MediaClip>>,
    /// Audio tracks, in document order.
    pub audio: Vec<AudioTrack>,
    /// Overlay tracks under the camera, bottom first.
    pub under: Vec<Lane>,
    /// The camera's keys and the runs they are laid over, `None` when the
    /// view is the whole frame always.
    pub camera: Option<(Vec<ParamKeys>, Vec<Segment>)>,
    /// Overlay tracks over the camera, bottom first.
    pub over: Vec<Lane>,
}

/// One overlay track: units whose spans do not overlap (most lanes hold
/// one), laid over the runs of the media they belong to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Lane {
    /// What the track shows.
    pub units: Vec<Unit>,
    /// Runs of the media the units are on, by timeline start, never
    /// overlapping.
    pub segments: Vec<Segment>,
}

/// One clip of a media file on a media track.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MediaClip {
    /// Media id.
    pub media: String,
    /// For audio: the index of the stream among the file's audio streams.
    pub audio_stream: Option<usize>,
    /// Timeline start.
    pub start_us: i64,
    /// Timeline length.
    pub len_us: i64,
    /// Source in point.
    pub source_in_us: i64,
    /// Speed.
    pub speed: f64,
    /// Clip gain.
    pub gain_db: f64,
    /// Where the centre of the picture goes in the frame (video only).
    pub centre: (f64, f64),
    /// Scale of the picture, 1 = its own pixels (video only).
    pub scale: f64,
    /// Show this one source frame for the whole clip (the hold of a video
    /// slide past its end).
    pub hold_us: Option<i64>,
}

/// One audio track.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AudioTrack {
    /// Muted.
    pub muted: bool,
    /// Track gain.
    pub gain_db: f64,
    /// Clips.
    pub clips: Vec<MediaClip>,
}

/// One overlay track: what it shows, when, and how it moves.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unit {
    /// What the clip is.
    pub look: Look,
    /// Source span in which it shows (`None`: open).
    pub span: (Option<i64>, Option<i64>),
    /// Fixed values of the clip's intrinsic parameters.
    pub statics: Vec<ParamSet>,
    /// Keyframed parameters, in source time.
    pub keys: Vec<ParamKeys>,
}

/// What an overlay clip is. Positions are frame pixels.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Look {
    /// A graphic clip of one drawing.
    Drawing(Drawing),
    /// A blurred copy of the media, cut to `rect`.
    Blur {
        media: String,
        rect: Rect,
        radius: f64,
        feather: f64,
        /// Size of the media's picture (to express the crop in percent).
        size: (u32, u32),
    },
    /// A mosaic copy of the media, visible inside `rect`.
    Pixelate {
        media: String,
        cell: f64,
        rect: Rect,
        size: (u32, u32),
    },
    /// The spotlight's dimming matte.
    Dim { grey: u8 },
    /// The spotlight's lit areas.
    Holes { grey: u8, holes: Vec<Hole> },
    /// A picture (cursor image, click ring), identified by a hash of its
    /// bytes.
    Image { png: Arc<Vec<u8>>, hash: u64 },
}

/// A parameter value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Val {
    /// A number.
    F(f64),
    /// A point.
    V(f64, f64),
}

/// A fixed parameter value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParamSet {
    pub effect: &'static str,
    pub param: &'static str,
    pub value: Val,
}

/// A keyframed parameter.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParamKeys {
    pub effect: &'static str,
    pub param: &'static str,
    pub keys: Vec<EKey>,
}

/// One engine keyframe, in source time: straight to the next unless held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EKey {
    pub t_us: i64,
    pub value: Val,
    pub hold: bool,
}

/// How a property moves between two of its keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Motion {
    /// Stays at the value of the first key.
    Hold,
    /// Moves in a straight line.
    Linear,
    /// Any other curve.
    Curve,
}

/// Step between samples of a curved move: one 60 fps frame.
pub(crate) const SAMPLE_US: i64 = 16_667;

/// Keyframes that reproduce a value moving through `breaks`.
///
/// `breaks` are the times at which the motion may change, each with how the
/// value moves from there to the next break (the last one's motion is not
/// used: after it the value stays). `eval` gives the exact value at any
/// time. Held and straight stretches become one key each; curved ones are
/// sampled every [`SAMPLE_US`], which matches the document's own evaluation
/// to within a frame's motion and costs nothing to render (M0: 3600 keys
/// render at the same speed as none).
pub(crate) fn sample_keys(breaks: &[(i64, Motion)], eval: impl Fn(i64) -> Val) -> Vec<EKey> {
    let mut out = Vec::new();
    for (i, &(t, motion)) in breaks.iter().enumerate() {
        let next = breaks.get(i + 1).map(|b| b.0);
        out.push(EKey {
            t_us: t,
            value: eval(t),
            hold: motion == Motion::Hold && next.is_some(),
        });
        if let (Motion::Curve, Some(end)) = (motion, next) {
            let mut s = t + SAMPLE_US;
            while s < end - SAMPLE_US / 4 {
                out.push(EKey {
                    t_us: s,
                    value: eval(s),
                    hold: false,
                });
                s += SAMPLE_US;
            }
        }
    }
    out.dedup_by(|b, a| a.t_us == b.t_us);
    out
}

/// FNV-1a of some bytes: a cheap key for picture bytes.
pub(crate) fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_and_held_stretches_are_one_key() {
        let keys = sample_keys(
            &[
                (0, Motion::Linear),
                (1_000_000, Motion::Hold),
                (2_000_000, Motion::Linear),
            ],
            |t| Val::F(t as f64),
        );
        assert_eq!(keys.len(), 3);
        assert!(!keys[0].hold && keys[1].hold && !keys[2].hold);
    }

    #[test]
    fn curves_are_sampled_every_frame() {
        let keys = sample_keys(&[(0, Motion::Curve), (1_000_000, Motion::Linear)], |t| {
            Val::F(t as f64)
        });
        assert!((59..=61).contains(&keys.len()), "{}", keys.len());
        assert!(keys.windows(2).all(|w| w[0].t_us < w[1].t_us));
        assert_eq!(keys.last().map(|k| k.t_us), Some(1_000_000));
    }
}
