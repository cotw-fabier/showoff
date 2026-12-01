//! Media export tests on generated sequences: a test-pattern still, a box
//! moving across it (clip-level motion keyframes) and a quiet tone, all
//! written into a temp dir and deleted afterwards. Exports are checked by
//! importing them back into the engine (size, codec, duration) and, for
//! WebP, by decoding with `image-webp`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use filmcraft_engine::Session;
use filmcraft_project::ItemId;
use filmcraft_time::TICKS_PER_SECOND;
use serde_json::{Value, json};

use super::media::{
    ExportError, ExportFormat, ExportPreset, Target, VideoCodec, export_sequence, output_size,
    run as run_engine, settings_for,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn exec(s: &mut Session, cmd: &str, p: Value) -> R<Value> {
    s.execute(cmd, p).map_err(|e| format!("{cmd}: {e}").into())
}

fn first_u64(v: &Value, key: &str) -> R<u64> {
    let x = &v[key];
    x.as_u64()
        .or_else(|| {
            x.get(0)
                .and_then(|c| c.as_u64().or_else(|| c.get("id").and_then(Value::as_u64)))
        })
        .ok_or_else(|| format!("no `{key}` in {v}").into())
}

/// A busy test pattern: colour ramps and a grid (so scaling and coding
/// have something to do).
fn write_pattern(path: &Path, w: u32, h: u32) -> R<()> {
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let grid = x % 64 == 0 || y % 64 == 0;
            if grid {
                px.extend_from_slice(&[240, 240, 240]);
            } else {
                px.extend_from_slice(&[
                    (x * 255 / w) as u8,
                    (y * 255 / h) as u8,
                    ((x ^ y) & 0xff) as u8,
                ]);
            }
        }
    }
    let f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut e = png::Encoder::new(f, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()?.write_image_data(&px)?;
    Ok(())
}

/// A 440 Hz tone at -30 dBFS, 48 kHz stereo 16-bit PCM.
fn write_tone(path: &Path, seconds: f64) -> R<()> {
    let rate = 48_000u32;
    let frames = (seconds * f64::from(rate)) as u32;
    let data_len = frames * 4;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        let v =
            ((i as f64 * 440.0 / f64::from(rate) * std::f64::consts::TAU).sin() * 1036.0) as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b)?;
    Ok(())
}

fn ticks(seconds: f64) -> i64 {
    (seconds * TICKS_PER_SECOND as f64) as i64
}

/// A `w` x `h` sequence at `fps` of `seconds`: pattern on V1, a box
/// moving on V2 (keyframed every half second), the tone on A1.
/// A flat "desktop app": title bar, sidebar, toolbar, lines of dark
/// "text" made of short runs, a few buttons. Few colours, large flat areas.
fn write_ui(path: &Path, w: u32, h: u32) -> R<()> {
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let c: [u8; 3] = if y < 40 {
                [45, 45, 52]
            } else if x < 260 {
                if (y - 40) % 36 < 22 && (y - 40) % 36 > 8 && x > 24 && x < 24 + (y * 37 % 160) + 40
                {
                    [70, 70, 80]
                } else {
                    [236, 236, 240]
                }
            } else if y < 90 {
                if (x - 260) % 120 < 90 && y > 52 && y < 80 {
                    [30, 110, 230]
                } else {
                    [250, 250, 252]
                }
            } else if (y - 90) % 28 > 8
                && (y - 90) % 28 < 20
                && (x - 300) % 70 < 52
                && x > 300
                && x < w - 200
            {
                [34, 34, 38]
            } else {
                [255, 255, 255]
            };
            px.extend_from_slice(&c);
        }
    }
    let f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut e = png::Encoder::new(f, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()?.write_image_data(&px)?;
    Ok(())
}

fn generated(dir: &Path, w: u32, h: u32, fps: f64, seconds: f64) -> R<(Session, ItemId)> {
    generated_with(dir, w, h, fps, seconds, false)
}

/// As [`generated`]; with `ui`, the background is [`write_ui`] and the
/// moving box is a 24 px "cursor".
fn generated_with(
    dir: &Path,
    w: u32,
    h: u32,
    fps: f64,
    seconds: f64,
    ui: bool,
) -> R<(Session, ItemId)> {
    let png = dir.join(if ui { "ui.png" } else { "pattern.png" });
    let wav = dir.join("tone.wav");
    if ui {
        write_ui(&png, w, h)?;
    } else {
        write_pattern(&png, w, h)?;
    }
    write_tone(&wav, seconds)?;
    let mut s = Session::default();
    let r = exec(
        &mut s,
        "file.import",
        json!({"paths": [png.to_string_lossy(), wav.to_string_lossy()]}),
    )?;
    let items = r["items"].as_array().ok_or("no items")?;
    let (still, tone) = (
        items.first().and_then(Value::as_u64).ok_or("no still")?,
        items.get(1).and_then(Value::as_u64).ok_or("no tone")?,
    );
    let r = exec(
        &mut s,
        "file.newSequence",
        json!({"name": "gen", "width": w, "height": h, "fps": fps, "video": 2, "audio": 1}),
    )?;
    let seq = ItemId(first_u64(&r, "sequence")?);
    exec(
        &mut s,
        "timeline.place",
        json!({"item": still, "track": "V1", "seconds": 0.0, "duration": {"seconds": seconds}, "audio": false}),
    )?;
    exec(
        &mut s,
        "timeline.place",
        json!({"item": tone, "audioTrack": "A1", "seconds": 0.0, "duration": {"seconds": seconds}, "video": false}),
    )?;
    let r = exec(
        &mut s,
        "graphics.newShape",
        json!({"shape": "rectangle", "position": [w as f64 / 2.0, h as f64 / 2.0],
               "size": if ui { [24.0, 24.0] } else { [w as f64 / 8.0, h as f64 / 8.0] },
               "seconds": seconds, "track": 1, "time": 0}),
    )?;
    let clip = first_u64(&r, "clip").or_else(|_| first_u64(&r, "clips"))?;
    let steps = (seconds * 2.0) as i64;
    for i in 0..=steps {
        let t = i as f64 / 2.0;
        let x = w as f64 * (0.5 + 0.4 * (t * 1.3).sin());
        let y = h as f64 * (0.5 + 0.4 * (t * 0.7).cos());
        exec(
            &mut s,
            "effects.setParam",
            json!({"clip": clip, "effect": "motion", "param": "position", "value": [x, y],
                   "time": ticks(t), "keyframe": true, "merge": "path"}),
        )?;
    }
    Ok((s, seq))
}

/// Imports `path` into a fresh session and returns what the engine sees:
/// (width, height, video codec, duration in s, audio streams).
fn probe(path: &Path) -> R<(u32, u32, String, f64, usize)> {
    let mut s = Session::default();
    let r = exec(
        &mut s,
        "file.import",
        json!({"paths": [path.to_string_lossy()]}),
    )?;
    let id = ItemId(first_u64(&r, "items")?);
    let m = s
        .project
        .item(id)
        .and_then(|i| i.as_media())
        .ok_or("not a media item")?;
    let (w, h, codec) = m.info.video.as_ref().map_or((0, 0, String::new()), |v| {
        (v.width, v.height, v.codec.clone())
    });
    Ok((
        w,
        h,
        codec,
        m.info.duration.0 as f64 / TICKS_PER_SECOND as f64,
        m.info.audio_streams.len(),
    ))
}

fn preset(format: ExportFormat) -> ExportPreset {
    ExportPreset {
        format,
        ..ExportPreset::default()
    }
}

fn run(
    s: &Session,
    seq: ItemId,
    p: &ExportPreset,
    path: &Path,
) -> Result<(PathBuf, f64, usize), ExportError> {
    let calls = std::cell::Cell::new(0usize);
    let t0 = Instant::now();
    let never = AtomicBool::new(false);
    let out = export_sequence(
        s,
        seq,
        p,
        path,
        |f, _| {
            assert!((0.0..=1.0).contains(&f));
            calls.set(calls.get() + 1);
        },
        &never,
    )?;
    Ok((out, t0.elapsed().as_secs_f64(), calls.get()))
}

#[test]
fn sizes_keep_aspect_and_never_grow() {
    assert_eq!(
        output_size((1920, 1080), Some(1280), Some(720), true),
        (1280, 720)
    );
    assert_eq!(
        output_size((1920, 1080), Some(3840), None, true),
        (1920, 1080)
    );
    assert_eq!(
        output_size((3440, 1440), Some(1920), Some(1080), true),
        (1920, 804)
    );
    assert_eq!(
        output_size((3440, 1440), Some(1280), Some(720), false),
        (1280, 536)
    );
    assert_eq!(
        output_size((1000, 3000), Some(1280), Some(720), true),
        (240, 720)
    );
    assert_eq!(output_size((1001, 601), None, None, true), (1000, 600));
    assert_eq!(output_size((1001, 601), None, None, false), (1001, 601));
    assert_eq!(output_size((3, 3), Some(1), Some(1), true), (2, 2));
}

#[test]
fn bitrate_follows_size_quality_and_codec() {
    let h264 = ExportPreset {
        codec: Some(VideoCodec::H264),
        ..ExportPreset::default()
    };
    let hevc = ExportPreset::default();
    let a = h264.bitrate_kbps(1920, 1080, 60.0);
    assert!((11_000..13_500).contains(&a), "{a}");
    assert!(hevc.bitrate_kbps(1920, 1080, 60.0) < a);
    let low = ExportPreset {
        quality: Some(10),
        ..h264.clone()
    };
    assert!(low.bitrate_kbps(1920, 1080, 60.0) < a / 3);
}

/// Every format from a 2 s 1280x720 30 fps generated sequence.
#[test]
fn exports_every_format() -> R<()> {
    let dir = tempfile::tempdir()?;
    let (s, seq) = generated(dir.path(), 1280, 720, 30.0, 2.0)?;

    // MP4, H.264, scaled down.
    let p = ExportPreset {
        codec: Some(VideoCodec::H264),
        max_width_px: Some(960),
        max_height_px: Some(960),
        ..ExportPreset::default()
    };
    let (out, secs, calls) = run(&s, seq, &p, &dir.path().join("a.mp4"))?;
    let (w, h, codec, dur, audio) = probe(&out)?;
    println!("h264: {w}x{h} {codec} {dur:.3}s audio {audio}, {secs:.2}s, {calls} progress calls");
    assert_eq!((w, h), (960, 540));
    assert!(codec.to_lowercase().contains("264"), "{codec}");
    assert!((dur - 2.0).abs() < 0.1, "{dur}");
    assert_eq!(audio, 1);
    assert!(calls >= 1);

    // MP4, HEVC at source size, no audio (if this Mac has the encoder).
    let p = ExportPreset {
        audio: false,
        ..ExportPreset::default()
    };
    match run(&s, seq, &p, &dir.path().join("b.mp4")) {
        Ok((out, secs, _)) => {
            let (w, h, codec, dur, audio) = probe(&out)?;
            println!("hevc: {w}x{h} {codec} {dur:.3}s audio {audio}, {secs:.2}s");
            assert_eq!((w, h), (1280, 720));
            assert!(
                codec.to_lowercase().contains("hevc") || codec.contains("265"),
                "{codec}"
            );
            assert_eq!(audio, 0);
        }
        Err(ExportError::Unavailable(m)) => println!("hevc unavailable: {m}"),
        Err(e) => return Err(e.into()),
    }

    // GIF, 480p at 10 fps.
    let p = ExportPreset {
        max_width_px: Some(854),
        max_height_px: Some(480),
        fps: Some(10.0),
        ..preset(ExportFormat::Gif)
    };
    let (out, secs, _) = run(&s, seq, &p, &dir.path().join("c.gif"))?;
    let gif = std::fs::read(&out)?;
    assert_eq!(&gif[..6], b"GIF89a");
    let (gw, gh) = (
        u16::from_le_bytes([gif[6], gif[7]]),
        u16::from_le_bytes([gif[8], gif[9]]),
    );
    assert_eq!((gw, gh), (853, 480));
    let mut d = gif::DecodeOptions::new().read_info(gif.as_slice())?;
    let (mut n, mut cs) = (0, 0u32);
    while let Some(f) = d.read_next_frame()? {
        n += 1;
        cs += u32::from(f.delay);
    }
    println!(
        "gif: {gw}x{gh} {n} frames {cs} cs {} bytes, {secs:.2}s",
        gif.len()
    );
    assert!((15..=20).contains(&n), "{n} frames");
    assert_eq!(cs, 200);

    // WebP, 320 wide at 10 fps.
    let p = ExportPreset {
        max_width_px: Some(320),
        fps: Some(10.0),
        ..preset(ExportFormat::Webp)
    };
    let (out, secs, _) = run(&s, seq, &p, &dir.path().join("d.webp"))?;
    let data = std::fs::read(&out)?;
    let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(&data))?;
    assert!(d.is_animated());
    assert_eq!(d.dimensions(), (320, 180));
    let n = d.num_frames();
    let mut total_ms = 0u32;
    let mut buf = vec![0u8; d.output_buffer_size().unwrap_or(0)];
    for _ in 0..n {
        total_ms += d.read_frame(&mut buf)?;
    }
    println!(
        "webp: 320x180 {n} frames {total_ms} ms {} bytes, {secs:.2}s",
        data.len()
    );
    assert!((15..=20).contains(&n), "{n} frames");
    assert_eq!(total_ms, 2000);
    assert!(!dir.path().join("d.webp.part").exists());

    // Audio only.
    let (out, _, _) = run(
        &s,
        seq,
        &preset(ExportFormat::M4a),
        &dir.path().join("e.m4a"),
    )?;
    let (w, _, _, dur, audio) = probe(&out)?;
    println!("m4a: {dur:.3}s audio {audio}");
    assert_eq!((w, audio), (0, 1));
    assert!((dur - 2.0).abs() < 0.1, "{dur}");
    let (out, _, _) = run(
        &s,
        seq,
        &preset(ExportFormat::Wav),
        &dir.path().join("f.wav"),
    )?;
    let wav = std::fs::read(&out)?;
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    println!("wav: {} bytes", wav.len());
    Ok(())
}

#[test]
fn cancel_stops_and_removes_the_file() -> R<()> {
    let dir = tempfile::tempdir()?;
    let (s, seq) = generated(dir.path(), 1280, 720, 30.0, 20.0)?;
    for (format, name) in [(ExportFormat::Mp4, "x.mp4"), (ExportFormat::Webp, "x.webp")] {
        let path = dir.path().join(name);
        let cancel = AtomicBool::new(false);
        let t0 = Instant::now();
        let p = ExportPreset {
            codec: Some(VideoCodec::H264),
            ..preset(format)
        };
        let r = export_sequence(
            &s,
            seq,
            &p,
            &path,
            |f, _| {
                if f > 0.05 {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
            &cancel,
        );
        println!("{name}: cancelled after {:.2}s", t0.elapsed().as_secs_f64());
        assert!(matches!(r, Err(ExportError::Cancelled)), "{r:?}");
        assert!(!path.exists());
    }
    Ok(())
}

/// GIF and WebP of the generated sequence (an exact still with one moving
/// box: what a screen recording with a cursor looks like before coding).
fn presets_generated_extra(s: &Session, seq: ItemId, dir: &Path) -> R<()> {
    for (label, p) in [
        (
            "GIF 720p 15 fps (generated)",
            ExportPreset {
                max_width_px: Some(1280),
                max_height_px: Some(720),
                fps: Some(15.0),
                ..preset(ExportFormat::Gif)
            },
        ),
        (
            "WebP 720p 15 fps (generated)",
            ExportPreset {
                max_width_px: Some(1280),
                max_height_px: Some(720),
                fps: Some(15.0),
                ..preset(ExportFormat::Webp)
            },
        ),
    ] {
        let path = dir.join(format!("g.{}", p.format.extension()));
        let (out, secs, _) = run(s, seq, &p, &path)?;
        let bytes = std::fs::metadata(&out)?.len();
        println!(
            "{label}: {secs:.2} s for 30 s ({:.1}x real time), {bytes} bytes",
            30.0 / secs
        );
    }
    Ok(())
}

/// The measurement in the notes: a generated 30 s 1080p60 sequence
/// exported with each preset, then that H.264 file exported again as a
/// "recording" (decode, composite, encode). Run with
/// `cargo test -p showoff-craft --release --lib export::tests::measure -- --ignored --nocapture`.
#[test]
#[ignore]
fn measure_30s_1080p() -> R<()> {
    let dir = tempfile::tempdir()?;
    let (s, seq) = generated(dir.path(), 1920, 1080, 60.0, 30.0)?;
    let presets: Vec<(&str, ExportPreset)> = vec![
        (
            "MP4 h264 1080p (generated)",
            ExportPreset {
                codec: Some(VideoCodec::H264),
                max_width_px: Some(1920),
                max_height_px: Some(1080),
                ..ExportPreset::default()
            },
        ),
        ("MP4 hevc source (generated)", ExportPreset::default()),
    ];
    presets_generated_extra(&s, seq, dir.path())?;
    let mut recording = None;
    for (label, p) in &presets {
        let path = dir.path().join(format!("{}.mp4", label.len()));
        match run(&s, seq, p, &path) {
            Ok((out, secs, _)) => {
                let bytes = std::fs::metadata(&out)?.len();
                println!(
                    "{label}: {secs:.2} s for 30 s ({:.1}x real time), {bytes} bytes",
                    30.0 / secs
                );
                if recording.is_none() {
                    recording = Some(out);
                }
            }
            Err(e) => println!("{label}: {e}"),
        }
    }
    let rec = recording.ok_or("no H.264 file to use as a recording")?;
    // The H.264 export as a recording: A/V clip on a sequence of its size.
    let mut s2 = Session::default();
    let r = exec(
        &mut s2,
        "file.import",
        json!({"paths": [rec.to_string_lossy()]}),
    )?;
    let item = first_u64(&r, "items")?;
    let r = exec(
        &mut s2,
        "file.newSequence",
        json!({"name": "rec", "width": 1920, "height": 1080, "fps": 60.0, "video": 1, "audio": 1}),
    )?;
    let seq2 = ItemId(first_u64(&r, "sequence")?);
    exec(
        &mut s2,
        "timeline.place",
        json!({"item": item, "track": "V1", "audioTrack": "A1", "seconds": 0.0}),
    )?;
    let rec_presets: Vec<(&str, ExportPreset)> = vec![
        (
            "MP4 h264 1080p (from a 1080p60 file)",
            ExportPreset {
                codec: Some(VideoCodec::H264),
                max_width_px: Some(1920),
                max_height_px: Some(1080),
                ..ExportPreset::default()
            },
        ),
        (
            "MP4 hevc source (from a 1080p60 file)",
            ExportPreset::default(),
        ),
        (
            "MP4 h264 720p (from a 1080p60 file)",
            ExportPreset {
                codec: Some(VideoCodec::H264),
                max_width_px: Some(1280),
                max_height_px: Some(720),
                ..ExportPreset::default()
            },
        ),
        (
            "GIF 720p 15 fps (from a 1080p60 file)",
            ExportPreset {
                max_width_px: Some(1280),
                max_height_px: Some(720),
                fps: Some(15.0),
                ..preset(ExportFormat::Gif)
            },
        ),
        (
            "GIF 480p 10 fps (from a 1080p60 file)",
            ExportPreset {
                max_width_px: Some(854),
                max_height_px: Some(480),
                fps: Some(10.0),
                ..preset(ExportFormat::Gif)
            },
        ),
        (
            "WebP 720p 15 fps (from a 1080p60 file)",
            ExportPreset {
                max_width_px: Some(1280),
                max_height_px: Some(720),
                fps: Some(15.0),
                ..preset(ExportFormat::Webp)
            },
        ),
        ("Audio M4A (from a 1080p60 file)", preset(ExportFormat::M4a)),
        ("Audio WAV (from a 1080p60 file)", preset(ExportFormat::Wav)),
    ];
    for (i, (label, p)) in rec_presets.iter().enumerate() {
        let path = dir.path().join(format!("r{i}.{}", p.format.extension()));
        match run(&s2, seq2, p, &path) {
            Ok((out, secs, calls)) => {
                let bytes = std::fs::metadata(&out)?.len();
                println!(
                    "{label}: {secs:.2} s for 30 s ({:.1}x real time), {bytes} bytes, {calls} progress calls",
                    30.0 / secs
                );
            }
            Err(e) => println!("{label}: {e}"),
        }
    }
    Ok(())
}

/// Our GIF writer against the engine's on screen-like content (a flat UI
/// still with a moving 24 px square) and on the noisy test pattern, 30 s
/// 1080p60 sources. Run with
/// `cargo test -p showoff-craft --release --lib export::tests::measure_gif -- --ignored --nocapture`.
#[test]
#[ignore]
fn measure_gif() -> R<()> {
    let presets = [
        ("720p 15 fps", Some(1280), Some(720), 15.0),
        ("480p 10 fps", Some(854), Some(480), 10.0),
    ];
    for ui in [true, false] {
        let dir = tempfile::tempdir()?;
        let (s, seq) = generated_with(dir.path(), 1920, 1080, 60.0, 30.0, ui)?;
        let content = if ui { "UI + cursor" } else { "noisy pattern" };
        for (label, mw, mh, fps) in presets {
            let p = ExportPreset {
                max_width_px: mw,
                max_height_px: mh,
                fps: Some(fps),
                ..preset(ExportFormat::Gif)
            };
            let ours = dir.path().join("ours.gif");
            let (_, secs, _) = run(&s, seq, &p, &ours)?;
            let bytes = std::fs::metadata(&ours)?.len();
            println!("GIF {label}, {content}, ours: {secs:.2} s, {bytes} bytes");
            let engine = dir.path().join("engine.gif");
            let target = Target { session: &s, seq };
            let (settings, _) = settings_for(&target, &p, &engine)?;
            let t0 = Instant::now();
            run_engine(&target, settings, &|_, _| {}, &AtomicBool::new(false))?;
            let secs = t0.elapsed().as_secs_f64();
            let bytes = std::fs::metadata(&engine)?.len();
            println!("GIF {label}, {content}, engine: {secs:.2} s, {bytes} bytes");
        }
    }
    Ok(())
}
