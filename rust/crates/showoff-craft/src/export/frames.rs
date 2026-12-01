//! Animated WebP and GIF export: the engine renders the frames (as an
//! uncompressed Targa sequence handed to an in-memory sink, never written
//! to disk) and [`AnimatedWebp`] or [`AnimatedGif`] encodes them in order.
//!
//! The engine renders a batch of frames in parallel and hands each to the
//! sink from its own thread, out of order. The sink parks frames until the
//! encoder takes them and blocks a frame that is more than [`AHEAD`] past
//! the one the encoder waits for, so memory stays bounded (about
//! `AHEAD` frames) whatever the length. The frame the encoder waits for is
//! never blocked, so this cannot deadlock.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use filmcraft_export::{ExportSettings, Format, OutputSink};

use super::gif::AnimatedGif;
use super::media::{ExportError, Job, Reporter, Target};
use crate::webp::AnimatedWebp;

/// Frames rendered ahead of the encoder at most.
const AHEAD: u64 = 12;
/// The virtual path the frames are "written" to; only its numbering is
/// read back.
const STEM: &str = "showoff-webp-frame";

#[derive(Default)]
struct Pending {
    /// The frame the encoder takes next.
    next: u64,
    frames: BTreeMap<u64, Vec<u8>>,
    /// The encoder stopped (cancelled or failed): refuse further frames.
    closed: bool,
}

#[derive(Default)]
struct Frames {
    m: Mutex<Pending>,
    cv: Condvar,
}

impl Frames {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, index: u64, data: Vec<u8>) -> std::io::Result<()> {
        let mut p = self.lock();
        while index > p.next + AHEAD && !p.closed {
            p = self.cv.wait(p).unwrap_or_else(PoisonError::into_inner);
        }
        if p.closed {
            return Err(std::io::Error::other("the WebP export stopped"));
        }
        p.frames.insert(index, data);
        self.cv.notify_all();
        Ok(())
    }

    /// Frame `next`, waiting up to `timeout`.
    fn take(&self, timeout: Duration) -> Option<Vec<u8>> {
        let mut p = self.lock();
        let n = p.next;
        if !p.frames.contains_key(&n) && !timeout.is_zero() {
            p = self
                .cv
                .wait_timeout(p, timeout)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let f = p.frames.remove(&n)?;
        p.next += 1;
        self.cv.notify_all();
        Some(f)
    }

    fn close(&self) {
        let mut p = self.lock();
        p.closed = true;
        p.frames.clear();
        self.cv.notify_all();
    }
}

/// The frame number in a path the engine made with
/// `image_sequence_path`: the digits between the stem and the extension.
fn frame_index(path: &str) -> Option<u64> {
    let name = Path::new(path).file_stem()?.to_str()?;
    name.strip_prefix(STEM)?.parse().ok()
}

/// Decodes an uncompressed true-colour Targa (what the engine's raw Targa
/// writer makes: 24 or 32 bits, bottom-up unless the descriptor says
/// otherwise) into RGBA8.
pub(super) fn decode_tga(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let head = data.get(..18)?;
    let id_len = head[0] as usize;
    let (cmap_type, image_type) = (head[1], head[2]);
    if cmap_type != 0 || image_type != 2 {
        return None;
    }
    let w = u16::from_le_bytes([head[12], head[13]]) as usize;
    let h = u16::from_le_bytes([head[14], head[15]]) as usize;
    let bpp = head[16] as usize / 8;
    let top_down = head[17] & 0x20 != 0;
    if !(bpp == 3 || bpp == 4) || w == 0 || h == 0 {
        return None;
    }
    let px = data.get(18 + id_len..18 + id_len + w * h * bpp)?;
    let mut out = vec![0u8; w * h * 4];
    for (y, src_row) in px.chunks_exact(w * bpp).enumerate() {
        let dst_y = if top_down { y } else { h - 1 - y };
        let dst = &mut out[dst_y * w * 4..(dst_y + 1) * w * 4];
        for (d, s) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src_row.chunks_exact(bpp))
        {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = if bpp == 4 { s[3] } else { 255 };
        }
    }
    Some((w as u32, h as u32, out))
}

/// Milliseconds from the start to frame `i` at `num/den` frames a second.
fn frame_ms(i: u64, num: i64, den: i64) -> u64 {
    let (num, den) = (num.max(1) as u128, den.max(1) as u128);
    ((i as u128 * 1000 * den + num / 2) / num) as u64
}

/// The writer an animation export feeds.
pub(super) enum Anim {
    /// Animated lossless WebP.
    Webp(AnimatedWebp),
    /// Our own animated GIF.
    Gif(AnimatedGif),
}

impl Anim {
    fn add(&mut self, rgba: &[u8], ms: u32) -> Result<(), String> {
        match self {
            Self::Webp(a) => a.add_frame(rgba, ms).map_err(|e| e.to_string()),
            Self::Gif(a) => a.add_frame(rgba, ms).map_err(|e| e.to_string()),
        }
    }

    fn finish(self) -> Result<Vec<u8>, String> {
        match self {
            Self::Webp(a) => a.finish().map_err(|e| e.to_string()),
            Self::Gif(a) => a.finish().map_err(|e| e.to_string()),
        }
    }
}

/// Renders the frames with the engine and writes them with `anim`.
pub(super) fn export_frames(
    target: &Target<'_>,
    mut settings: ExportSettings,
    size: (u32, u32),
    mut anim: Anim,
    path: &Path,
    progress: &dyn Fn(f64, Option<f64>),
    cancel: &AtomicBool,
) -> Result<(), ExportError> {
    let rate = match settings.frame_rate {
        Some(r) => r,
        None => target
            .session
            .project
            .sequence(target.seq)
            .map(|q| q.settings.frame_rate)
            .ok_or_else(|| ExportError::Invalid("the project has no such sequence".into()))?,
    };
    let frames = Arc::new(Frames::default());
    let sink_frames = frames.clone();
    settings.format = Format::TgaSequence;
    settings.alpha = false;
    settings.include_audio = false;
    settings.path = format!("/{STEM}.tga");
    settings.sink = Some(OutputSink(Arc::new(move |p: &str, data: Vec<u8>| {
        let i = frame_index(p)
            .ok_or_else(|| std::io::Error::other("unexpected frame name from the engine"))?;
        sink_frames.put(i, data)
    })));

    let job = Job::start(target, settings)?;
    let mut rep = Reporter::new(progress);
    let mut i = 0u64;
    let mut failure = None;
    let mut cancelled = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        // Read before taking: once the job has finished, every frame it
        // rendered is already parked.
        let finished = job.is_finished();
        let Some(tga) = frames.take(Duration::from_millis(20)) else {
            if finished {
                break;
            }
            report(&mut rep, &job, i);
            continue;
        };
        let decoded = decode_tga(&tga).filter(|(w, h, _)| (*w, *h) == size);
        let Some((_, _, rgba)) = decoded else {
            failure = Some(ExportError::Engine(format!(
                "frame {i} did not come back as a {}x{} picture",
                size.0, size.1
            )));
            break;
        };
        let ms = frame_ms(i + 1, rate.num, rate.den) - frame_ms(i, rate.num, rate.den);
        if let Err(e) = anim.add(&rgba, ms as u32) {
            failure = Some(ExportError::Engine(e));
            break;
        }
        i += 1;
        report(&mut rep, &job, i);
    }
    if cancelled || failure.is_some() {
        job.cancel();
        frames.close();
    }
    let joined = job.join(cancelled);
    frames.close();
    if cancelled {
        return Err(ExportError::Cancelled);
    }
    if let Some(e) = failure {
        return Err(e);
    }
    joined?;
    if i == 0 {
        return Err(ExportError::Engine("the engine rendered no frames".into()));
    }
    let data = anim.finish().map_err(ExportError::Engine)?;
    write_atomically(path, &data)
}

fn report(rep: &mut Reporter<'_>, job: &Job, encoded: u64) {
    let total = job.progress.total.load(Ordering::Relaxed).max(1);
    rep.report(
        encoded as f64 / total as f64,
        job.progress.eta().map(|d| d.as_secs_f64()),
    );
}

/// Writes `data` beside `path` and renames it into place, so a reader
/// never sees half a file.
pub(super) fn write_atomically(path: &Path, data: &[u8]) -> Result<(), ExportError> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, data)
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            ExportError::Io(e.to_string())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_names_and_times() {
        let p = filmcraft_export::image_sequence_path(&format!("/{STEM}.tga"), 42, 1000);
        assert_eq!(frame_index(&p), Some(42));
        assert_eq!(frame_index("/other007.tga"), None);
        // 15 fps: 67, 66, 67 ms...; sums stay exact.
        let d: Vec<u64> = (0..3)
            .map(|i| frame_ms(i + 1, 15, 1) - frame_ms(i, 15, 1))
            .collect();
        assert_eq!(d, vec![67, 66, 67]);
        assert_eq!(frame_ms(15, 15, 1), 1000);
        assert_eq!(frame_ms(30_000, 30_000, 1001), 1_001_000);
    }

    #[test]
    fn decodes_bottom_up_targa() {
        // 1x2, bottom row first, BGR: blue then red.
        let mut f = vec![0u8; 18];
        f[2] = 2;
        f[12] = 1;
        f[14] = 2;
        f[16] = 24;
        f.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
        let Some((w, h, px)) = decode_tga(&f) else {
            panic!("not decoded");
        };
        assert_eq!((w, h), (1, 2));
        assert_eq!(px, vec![255, 0, 0, 255, 0, 0, 255, 255]);
    }

    #[test]
    fn frames_wait_in_order_and_close() {
        let f = Frames::default();
        assert!(f.put(1, vec![1]).is_ok());
        assert!(f.take(Duration::ZERO).is_none(), "frame 0 not there yet");
        assert!(f.put(0, vec![0]).is_ok());
        assert_eq!(f.take(Duration::ZERO), Some(vec![0]));
        assert_eq!(f.take(Duration::ZERO), Some(vec![1]));
        f.close();
        assert!(f.put(2, vec![2]).is_err());
    }
}
