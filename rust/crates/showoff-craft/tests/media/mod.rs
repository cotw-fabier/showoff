//! Generated test recordings for the video tests: no screen, no
//! microphone. A recording is made by the engine itself (its own H.264
//! encoder and AAC), in a temp dir the caller deletes.
//!
//! The picture: a dark grey frame with a white square that moves straight
//! from the left edge to the right edge over the recording, so the square's
//! centre says which source time a frame shows. The sound: a quiet 440 Hz
//! tone (-26 dBFS) for the whole length.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use filmcraft_engine::Session;
use serde_json::{Value, json};

/// Size of the moving square, pixels.
pub const SQUARE: f64 = 40.0;
/// Amplitude of the tone.
pub const TONE: f32 = 0.05;

/// A generated recording.
pub struct Recording {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub duration_us: i64,
}

impl Recording {
    /// Where the square's centre is at source time `t_us`.
    pub fn square_x(&self, t_us: i64) -> f64 {
        let w = f64::from(self.width);
        let u = (t_us as f64 / self.duration_us as f64).clamp(0.0, 1.0);
        SQUARE / 2.0 + (w - SQUARE) * u
    }

    /// Source time at which the square's centre is at `x` (inverse of
    /// [`Recording::square_x`]).
    pub fn time_at_x(&self, x: f64) -> i64 {
        let w = f64::from(self.width);
        ((x - SQUARE / 2.0) / (w - SQUARE) * self.duration_us as f64).round() as i64
    }
}

fn ticks(us: i64) -> i64 {
    us * 254_016
}

/// A mono WAV of a tone, 48 kHz, 16-bit.
fn tone_wav(seconds: f64) -> Vec<u8> {
    let rate = 48_000u32;
    let n = (seconds * f64::from(rate)) as u32;
    let mut out = Vec::with_capacity(44 + n as usize * 2);
    let data = n * 2;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for i in 0..n {
        let t = f64::from(i) / f64::from(rate);
        let v = (t * 440.0 * std::f64::consts::TAU).sin() * f64::from(TONE);
        out.extend_from_slice(&((v * 32767.0) as i16).to_le_bytes());
    }
    out
}

fn exec(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, p)
        .unwrap_or_else(|e| panic!("{cmd} failed: {e}"))
}

/// Make a recording of `width` x `height` at `fps`, `seconds` long, at
/// `dir/name`. `format` is the engine's export format (`"h264"`, or
/// `"hevc"` when VideoToolbox is registered).
pub fn make(
    dir: &Path,
    name: &str,
    width: u32,
    height: u32,
    fps: f64,
    seconds: f64,
    format: &str,
) -> Recording {
    make_with_gop(dir, name, width, height, fps, seconds, format, 1.0)
}

/// [`make`] with a key frame every `gop_s` seconds (the recorder writes one
/// a second).
#[allow(clippy::too_many_arguments)]
pub fn make_with_gop(
    dir: &Path,
    name: &str,
    width: u32,
    height: u32,
    fps: f64,
    seconds: f64,
    format: &str,
    gop_s: f64,
) -> Recording {
    showoff_craft::register_platform();
    let mut s = Session::default();
    let wav = dir.join(format!("{name}.tone.wav"));
    std::fs::write(&wav, tone_wav(seconds)).unwrap();
    let r = exec(
        &mut s,
        "file.newSequence",
        json!({"name": "gen", "width": width, "height": height, "fps": fps, "video": 2, "audio": 1}),
    );
    let _seq = r["sequence"].as_u64().unwrap();
    let r = exec(
        &mut s,
        "file.newColorMatte",
        json!({"width": width, "height": height, "color": "#303030", "seconds": seconds}),
    );
    let matte = r["item"].as_u64().unwrap();
    let dur = json!({"seconds": seconds});
    exec(
        &mut s,
        "timeline.place",
        json!({"item": matte, "track": "V1", "frame": 0, "duration": dur, "audio": false}),
    );
    let r = exec(
        &mut s,
        "file.import",
        json!({"paths": [wav.to_str().unwrap()]}),
    );
    let tone = r["items"][0].as_u64().unwrap();
    exec(
        &mut s,
        "timeline.place",
        json!({"item": tone, "track": "A1", "frame": 0, "video": false}),
    );
    let (w, h) = (f64::from(width), f64::from(height));
    let r = exec(
        &mut s,
        "graphics.newShape",
        json!({"shape": "rectangle", "position": [w / 2.0, h / 2.0], "size": [SQUARE, SQUARE], "track": 1, "time": 0, "seconds": seconds}),
    );
    let clip = r["clip"].as_u64().unwrap();
    let layer = r["layer"].as_u64().unwrap();
    exec(
        &mut s,
        "graphics.set",
        json!({"clip": clip, "layer": layer, "props": {"fill": true, "fill_color": [1.0, 1.0, 1.0, 1.0], "stroke": false}}),
    );
    let dur_us = (seconds * 1e6).round() as i64;
    let rec = Recording {
        path: dir.join(name),
        width,
        height,
        duration_us: dur_us,
    };
    for (t, x) in [(0, rec.square_x(0)), (dur_us, rec.square_x(dur_us))] {
        exec(
            &mut s,
            "effects.setParam",
            json!({"clip": clip, "effect": "motion", "param": "position", "value": [x, h / 2.0], "time": ticks(t), "keyframe": true}),
        );
    }
    exec(
        &mut s,
        "file.exportMedia",
        json!({"path": rec.path.to_str().unwrap(), "format": format, "audio": true, "audioCodec": "aac", "keyframeDistance": (fps * gop_s).round().max(1.0) as u32, "wait": true}),
    );
    let _ = std::fs::remove_file(&wav);
    rec
}

/// The x of the centre of the bright square on row `y`, if any.
pub fn find_square(img: &showoff_craft::Image, y: u32) -> Option<f64> {
    let mut sum = 0.0;
    let mut n = 0.0;
    for x in 0..img.width_px {
        let p = img.pixel(x, y)?;
        if p[0] > 200 && p[1] > 200 && p[2] > 200 {
            sum += f64::from(x);
            n += 1.0;
        }
    }
    (n > 0.0).then(|| sum / n + 0.5)
}

/// Width of the bright run on row `y`.
pub fn square_width(img: &showoff_craft::Image, y: u32) -> u32 {
    (0..img.width_px)
        .filter(|&x| {
            img.pixel(x, y)
                .is_some_and(|p| p[0] > 200 && p[1] > 200 && p[2] > 200)
        })
        .count() as u32
}
