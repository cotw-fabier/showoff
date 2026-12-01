//! What the timeline draws: an audio track's waveform and the video lane's
//! filmstrip. Both read the media through the engine's decoders.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use filmcraft_media::FrameRequest;
use filmcraft_project::ItemId;
use filmcraft_render::SourceProvider;
use showoff_timeline::{StreamKind, TrackKind, VideoDocument};

use super::project::VideoProject;
use super::time::tick;
use crate::error::CraftError;

/// Peaks of a media stream's sound, kept per media file and stream.
#[derive(Debug, Clone)]
pub(crate) struct Envelope {
    pub media: String,
    pub stream: usize,
    /// Largest absolute sample of each block of [`ENVELOPE_US`], all
    /// channels.
    pub peaks: Arc<Vec<f32>>,
}

/// Length of one envelope block, microseconds (100 a second: finer than
/// any timeline zoom needs).
pub(crate) const ENVELOPE_US: i64 = 10_000;
/// Rate the envelope is read at: the decoder's own for AAC at 48 kHz.
const READ_RATE: u32 = 48_000;
/// Samples read per decoder call.
const READ_FRAMES: usize = 48_000;

/// A frame of the filmstrip: where on the timeline, and the PNG.
#[derive(Debug, Clone, PartialEq)]
pub struct FilmstripFrame {
    /// Timeline time the picture is from.
    pub t_us: i64,
    /// The PNG.
    pub path: PathBuf,
}

impl VideoProject {
    /// Peaks of audio track `track` of `doc` over the track's timeline
    /// length in `buckets` equal parts, each 0 to 1 (the largest sample in
    /// it, after clip and track gain; clipped at 1). A muted track reports
    /// its peaks all the same. Empty when the track has no clips.
    ///
    /// The first call for a media stream decodes all of its sound once
    /// (Finding in the notes: about a second for ten minutes); later calls
    /// cost microseconds.
    pub fn waveform(
        &mut self,
        doc: &VideoDocument,
        track: u64,
        buckets: u32,
    ) -> Result<Vec<f32>, CraftError> {
        let t = doc
            .track(track)
            .filter(|t| t.kind == TrackKind::Audio)
            .ok_or_else(|| CraftError::Media(format!("no audio track {track}")))?;
        let end = t.clips.iter().map(|c| c.end_us()).max().unwrap_or(0);
        let buckets = buckets.clamp(1, 1 << 16) as usize;
        if end <= 0 {
            return Ok(Vec::new());
        }
        let mut out = vec![0f32; buckets];
        let track_gain = db(f64::from(t.gain_db));
        for c in &t.clips {
            let stream = c.stream.and_then(|s| {
                doc.media(&c.media).map(|m| {
                    m.streams
                        .iter()
                        .filter(|x| x.kind == StreamKind::Audio && x.index < s)
                        .count()
                })
            });
            let env = self.envelope(&c.media, stream.unwrap_or(0))?;
            let gain = (track_gain * db(f64::from(c.gain_db))) as f32;
            let first = (c.start_us as i128 * buckets as i128 / end as i128) as usize;
            let last = (((c.end_us() as i128 * buckets as i128 + end as i128 - 1) / end as i128)
                as usize)
                .min(buckets);
            for (b, slot) in out.iter_mut().enumerate().take(last).skip(first) {
                let t0 = (b as i128 * end as i128 / buckets as i128) as i64;
                let t1 = ((b as i128 + 1) * end as i128 / buckets as i128) as i64;
                let (t0, t1) = (t0.max(c.start_us), t1.min(c.end_us()));
                if t1 <= t0 {
                    continue;
                }
                let (s0, s1) = (c.source_at(t0), c.source_at(t1 - 1));
                let i0 = (s0 / ENVELOPE_US).max(0) as usize;
                let i1 = (s1 / ENVELOPE_US).max(0) as usize;
                let peak = env
                    .get(i0..=i1.min(env.len().saturating_sub(1)))
                    .map_or(0.0, |s| s.iter().copied().fold(0f32, f32::max));
                *slot = slot.max((peak * gain).min(1.0));
            }
        }
        Ok(out)
    }

    /// The peaks of a media stream, decoded once.
    fn envelope(&mut self, media: &str, stream: usize) -> Result<Arc<Vec<f32>>, CraftError> {
        if let Some(e) = self
            .envelopes
            .iter()
            .find(|e| e.media == media && e.stream == stream)
        {
            return Ok(Arc::clone(&e.peaks));
        }
        let start = Instant::now();
        let item = self.media_item(media)?;
        let provider = self.shared().provider(&self.session().project);
        let source = provider
            .source(ItemId(item))
            .ok_or_else(|| CraftError::Media(format!("cannot open `{media}`")))?;
        let duration_us = source.info().duration.0 / super::time::TICKS_PER_US;
        let block = (i64::from(READ_RATE) * ENVELOPE_US / 1_000_000) as usize;
        let total = (duration_us.max(0) as i128 * i128::from(READ_RATE) / 1_000_000) as i64;
        let mut peaks = Vec::with_capacity((duration_us / ENVELOPE_US + 1) as usize);
        let mut pos = 0i64;
        while pos < total {
            let n = READ_FRAMES.min((total - pos) as usize);
            let buf = match source.audio_stream(stream, pos, n, READ_RATE) {
                Ok(b) => b,
                Err(_) => break,
            };
            let frames = buf.frames();
            for k in (0..frames).step_by(block.max(1)) {
                let end = (k + block).min(frames);
                let p = buf
                    .channels
                    .iter()
                    .flat_map(|c| c.get(k..end).unwrap_or(&[]))
                    .fold(0f32, |m, x| m.max(x.abs()));
                peaks.push(p);
            }
            if frames == 0 {
                break;
            }
            pos += n as i64;
        }
        let peaks = Arc::new(peaks);
        self.envelope_ms += start.elapsed().as_secs_f64() * 1000.0;
        self.envelopes.push(Envelope {
            media: media.to_string(),
            stream,
            peaks: Arc::clone(&peaks),
        });
        Ok(peaks)
    }

    /// `count` pictures of the video lane at even steps over the timeline
    /// (each from the middle of its step), `height_px` tall, written as
    /// PNGs into `dir`. A step that falls in a gap is a black picture. The
    /// pictures are the recording's own frames, without annotations or the
    /// camera. Blocks: about one seek per picture (Findings in the notes);
    /// see [`VideoProject::filmstrip_job`] to run it on another thread.
    pub fn filmstrip(
        &self,
        doc: &VideoDocument,
        count: u32,
        height_px: u32,
        dir: &Path,
    ) -> Result<Vec<FilmstripFrame>, CraftError> {
        self.filmstrip_job(doc, count, height_px, dir)?.run()
    }

    /// [`VideoProject::filmstrip`] as a job that can run on any thread
    /// (it only reads the media), so the editing thread is not held up.
    pub fn filmstrip_job(
        &self,
        doc: &VideoDocument,
        count: u32,
        height_px: u32,
        dir: &Path,
    ) -> Result<FilmstripJob, CraftError> {
        let count = count.clamp(1, 1000);
        let height_px = height_px.clamp(8, 1024);
        let duration = doc.duration_us();
        let (sw, sh) = doc
            .primary_media()
            .and_then(|m| Some((m.width_px?, m.height_px?)))
            .unwrap_or_else(|| self.frame_size());
        let width_px =
            ((f64::from(sw) * f64::from(height_px) / f64::from(sh.max(1))).round() as u32).max(1);
        // A picture between key frames costs a decode from the key frame
        // before it. When the pictures are far enough apart, take each one
        // at the whole second (or half second) before its step's middle,
        // where the recorder puts key frames: one decode each.
        let step = duration / i64::from(count);
        let grid = if step >= 1_000_000 {
            1_000_000
        } else if step >= 500_000 {
            500_000
        } else {
            1
        };
        let mut samples = Vec::with_capacity(count as usize);
        for i in 0..count {
            let mut t = ((f64::from(i) + 0.5) / f64::from(count) * duration as f64) as i64;
            let at = match doc.clip_at(t) {
                Some((_, clip)) => {
                    let mut s = clip.source_at(t);
                    let snapped = s.div_euclid(grid) * grid;
                    if let Some(ts) = clip.timeline_at(snapped) {
                        s = snapped;
                        t = ts;
                    }
                    // A hold shows the frame at its in point (clamped to the
                    // file, as the preview does); any time past a video's
                    // end shows the last frame; an image's source time is
                    // free.
                    if let Some(m) = doc.media(&clip.media) {
                        if m.kind == showoff_timeline::MediaKind::Video && m.duration_us > 0 {
                            let last = (m.duration_us - 20_000).max(0);
                            s = if clip.hold {
                                clip.source_in_us.clamp(0, last)
                            } else {
                                s.min(last)
                            };
                        } else if m.kind == showoff_timeline::MediaKind::Image {
                            s = 0;
                        }
                    }
                    Some((self.media_item(&clip.media)?, s))
                }
                None => None,
            };
            samples.push((t, at));
        }
        Ok(FilmstripJob {
            provider: self.shared().provider(&self.session().project),
            samples,
            size: (width_px, height_px),
            dir: dir.to_path_buf(),
            stamp: self.revision(),
        })
    }
}

/// A filmstrip to make (see [`VideoProject::filmstrip_job`]).
pub struct FilmstripJob {
    provider: filmcraft_engine::media_pool::PoolProvider,
    /// Timeline time, and the media item and source time shown there.
    samples: Vec<(i64, Option<(u64, i64)>)>,
    size: (u32, u32),
    dir: PathBuf,
    stamp: u64,
}

impl FilmstripJob {
    /// Decode, scale and write the pictures.
    pub fn run(self) -> Result<Vec<FilmstripFrame>, CraftError> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| CraftError::Media(format!("cannot make {}: {e}", self.dir.display())))?;
        let (width_px, height_px) = self.size;
        let mut out = Vec::with_capacity(self.samples.len());
        for (i, (t, at)) in self.samples.iter().enumerate() {
            let picture = at.and_then(|(item, s)| {
                let src = self.provider.source(ItemId(item))?;
                let full = src.info().video.as_ref().map_or(1, |v| v.height.max(1));
                let scale = (height_px as f32 / full as f32).min(1.0);
                src.video_frame(FrameRequest {
                    time: tick(s),
                    scale,
                })
                .ok()
            });
            let rgba = match picture {
                Some(f) => {
                    // Halve on the Y'CbCr planes first: a 4K frame is 33 MB
                    // as RGBA, a filmstrip picture a few KB.
                    let n = (f.height / (height_px * 2).max(1)).max(1) as usize;
                    let small = f.box_decimated(n);
                    let f = small.as_ref().unwrap_or(&f);
                    resize(&f.to_rgba8(), f.width, f.height, width_px, height_px)
                }
                None => {
                    let mut black = vec![0u8; (width_px * height_px * 4) as usize];
                    black.chunks_mut(4).for_each(|p| p[3] = 255);
                    black
                }
            };
            let path = self.dir.join(format!("strip-{}-{i}.png", self.stamp));
            write_png(&path, width_px, height_px, &rgba)?;
            out.push(FilmstripFrame { t_us: *t, path });
        }
        Ok(out)
    }
}

fn db(v: f64) -> f64 {
    10f64.powf(v / 20.0)
}

/// Box-filtered resize of straight RGBA8 (good enough for thumbnails).
fn resize(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let (sw, sh, dw, dh) = (sw as usize, sh as usize, dw as usize, dh as usize);
    let mut out = vec![0u8; dw * dh * 4];
    if sw == 0 || sh == 0 || src.len() < sw * sh * 4 {
        return out;
    }
    for y in 0..dh {
        let y0 = y * sh / dh;
        let y1 = ((y + 1) * sh / dh).max(y0 + 1).min(sh);
        for x in 0..dw {
            let x0 = x * sw / dw;
            let x1 = ((x + 1) * sw / dw).max(x0 + 1).min(sw);
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = (yy * sw + xx) * 4;
                    for (a, v) in acc.iter_mut().zip(&src[i..i + 4]) {
                        *a += u32::from(*v);
                    }
                    n += 1;
                }
            }
            let o = (y * dw + x) * 4;
            for (k, a) in acc.iter().enumerate() {
                out[o + k] = (a / n.max(1)) as u8;
            }
        }
    }
    out
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), CraftError> {
    let file = std::fs::File::create(path)
        .map_err(|e| CraftError::Media(format!("cannot write {}: {e}", path.display())))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc
        .write_header()
        .map_err(|e| CraftError::Media(format!("PNG: {e}")))?;
    writer
        .write_image_data(rgba)
        .map_err(|e| CraftError::Media(format!("PNG: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_averages() {
        let src = vec![
            0, 0, 0, 255, 255, 255, 255, 255, //
            255, 255, 255, 255, 0, 0, 0, 255,
        ];
        let out = resize(&src, 2, 2, 1, 1);
        assert_eq!(out, vec![127, 127, 127, 255]);
    }
}
