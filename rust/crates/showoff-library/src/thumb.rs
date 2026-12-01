//! Thumbnails: area-averaged downscale, and the worker thread that makes
//! them after `add_still` has returned.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;

use showoff_dest::{AlphaMode, ColorProfile, Format, Image, ImageRef, PixelFormat, encode};

use crate::error::LibraryError;
use crate::manifest::{Manifest, POSTER_FILE, STILL_FILE, THUMB_FILE, write_in_bundle};
use crate::types::Kind;
use crate::types::{LibraryEvent, Listener};

/// The thumbnail's longer side, in pixels. Enough for a 320-point grid cell
/// or the corner preview on a 2x display.
pub const THUMB_MAX_PX: u32 = 640;

/// The size an image is scaled to: fitted inside `max` by `max`, never
/// enlarged, never below one pixel.
pub fn thumb_size(width_px: u32, height_px: u32, max: u32) -> (u32, u32) {
    let (w, h, max) = (
        u64::from(width_px.max(1)),
        u64::from(height_px.max(1)),
        u64::from(max.max(1)),
    );
    let longest = w.max(h);
    if longest <= max {
        return (w as u32, h as u32);
    }
    let scale = |side: u64| ((side * max + longest / 2) / longest).clamp(1, max) as u32;
    (scale(w), scale(h))
}

/// Scales `image` down to fit `max` by `max` pixels by averaging each
/// destination pixel's source area, with alpha handled in premultiplied
/// space so transparent edges do not fringe. The result is tightly packed
/// RGBA, opaque or straight alpha, with the source's colour profile.
pub fn downscale(image: ImageRef<'_>, max: u32) -> Result<Image, LibraryError> {
    image.validate()?;
    let (sw, sh) = (image.width_px as usize, image.height_px as usize);
    let (dw, dh) = thumb_size(image.width_px, image.height_px, max);
    let (dw, dh) = (dw as usize, dh as usize);
    let (r, b) = match image.format {
        PixelFormat::Bgra8 => (2, 0),
        PixelFormat::Rgba8 => (0, 2),
    };
    // Source span of each destination column and row.
    let span = |i: usize, dst: usize, src: usize| {
        let start = i * src / dst;
        (start, ((i + 1) * src / dst).max(start + 1).min(src))
    };
    let columns: Vec<(usize, usize)> = (0..dw).map(|x| span(x, dw, sw)).collect();
    let mut out = vec![0u8; dw * dh * 4];
    let mut sums = vec![[0u64; 4]; dw];
    for (y, out_row) in out.chunks_exact_mut(dw * 4).enumerate() {
        sums.fill([0; 4]);
        let (y0, y1) = span(y, dh, sh);
        for sy in y0..y1 {
            let row = image.row(sy);
            for (sum, &(x0, x1)) in sums.iter_mut().zip(&columns) {
                for px in row[x0 * 4..x1 * 4].as_chunks::<4>().0.iter() {
                    let (cr, cg, cb, a) = (
                        u64::from(px[r]),
                        u64::from(px[1]),
                        u64::from(px[b]),
                        u64::from(px[3]),
                    );
                    match image.alpha {
                        AlphaMode::Opaque | AlphaMode::Premultiplied => {
                            sum[0] += cr;
                            sum[1] += cg;
                            sum[2] += cb;
                        }
                        AlphaMode::Straight => {
                            sum[0] += cr * a;
                            sum[1] += cg * a;
                            sum[2] += cb * a;
                        }
                    }
                    sum[3] += a;
                }
            }
        }
        for ((sum, &(x0, x1)), px) in sums
            .iter()
            .zip(&columns)
            .zip(out_row.as_chunks_mut::<4>().0.iter_mut())
        {
            let count = ((x1 - x0) * (y1 - y0)) as u64;
            let rounded = |n: u64, d: u64| ((n + d / 2) / d).min(255) as u8;
            match image.alpha {
                AlphaMode::Opaque => {
                    px[0] = rounded(sum[0], count);
                    px[1] = rounded(sum[1], count);
                    px[2] = rounded(sum[2], count);
                    px[3] = 255;
                }
                AlphaMode::Premultiplied | AlphaMode::Straight => {
                    // Mean colour over mean alpha gives straight colour;
                    // premultiplied sums need scaling back by 255.
                    let unit = if image.alpha == AlphaMode::Premultiplied {
                        255
                    } else {
                        1
                    };
                    if sum[3] == 0 {
                        px.fill(0);
                    } else {
                        px[0] = rounded(sum[0] * unit, sum[3]);
                        px[1] = rounded(sum[1] * unit, sum[3]);
                        px[2] = rounded(sum[2] * unit, sum[3]);
                        px[3] = rounded(sum[3], count);
                    }
                }
            }
        }
    }
    let alpha = if image.alpha == AlphaMode::Opaque {
        AlphaMode::Opaque
    } else {
        AlphaMode::Straight
    };
    Ok(
        Image::new(dw as u32, dh as u32, PixelFormat::Rgba8, alpha, out)?
            .with_color(image.color.clone()),
    )
}

/// A PNG thumbnail of `image`, at most `max` pixels on its longer side.
pub fn thumbnail_png(image: ImageRef<'_>, max: u32) -> Result<Vec<u8>, LibraryError> {
    let small = downscale(image, max)?;
    Ok(encode(small.as_ref(), Format::Png, 0)?)
}

/// Width and height from a PNG's header, without decoding it.
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if png.len() < 24 || &png[..8] != SIGNATURE || &png[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    (width > 0 && height > 0).then_some((width, height))
}

/// Decodes a PNG file to straight RGBA.
pub(crate) fn decode_png(path: &Path) -> Result<Image, LibraryError> {
    let bad = |message: String| LibraryError::Invalid(format!("{}: {message}", path.display()));
    let file = fs::File::open(path).map_err(|e| LibraryError::io(path, e))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| bad(e.to_string()))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| bad("image too large".into()))?;
    let mut buffer = vec![0u8; size];
    let frame = reader
        .next_frame(&mut buffer)
        .map_err(|e| bad(e.to_string()))?;
    buffer.truncate(frame.buffer_size());
    let info = reader.info();
    let color = match (&info.icc_profile, info.srgb) {
        (Some(icc), _) => ColorProfile::Icc(Arc::from(icc.as_ref())),
        (None, Some(_)) => ColorProfile::Srgb,
        (None, None) => ColorProfile::Unspecified,
    };
    let (data, alpha) = match frame.color_type {
        png::ColorType::Rgba => (buffer, AlphaMode::Straight),
        png::ColorType::Rgb => (
            buffer
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            AlphaMode::Opaque,
        ),
        png::ColorType::Grayscale => (
            buffer.iter().flat_map(|&v| [v, v, v, 255]).collect(),
            AlphaMode::Opaque,
        ),
        png::ColorType::GrayscaleAlpha => (
            buffer
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            AlphaMode::Straight,
        ),
        png::ColorType::Indexed => return Err(bad("palette was not expanded".into())),
    };
    Ok(Image::new(frame.width, frame.height, PixelFormat::Rgba8, alpha, data)?.with_color(color))
}

/// The picture a bundle's thumbnail shows: a video's poster; the edited
/// image when the manifest names one that exists; otherwise the still as
/// captured.
fn thumb_source(bundle: &Path) -> PathBuf {
    let manifest = Manifest::read(bundle).ok();
    if let Some(manifest) = &manifest
        && matches!(manifest.kind, Kind::Video | Kind::Storyboard | Kind::Show)
    {
        return bundle.join(manifest.poster.as_deref().unwrap_or(POSTER_FILE));
    }
    manifest
        .and_then(|manifest| manifest.edited_picture().map(|e| bundle.join(&e.file)))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| bundle.join(STILL_FILE))
}

/// Makes `thumb.png` in `bundle`, from `pixels` when given and otherwise by
/// decoding the bundle's picture (the edited one, if there is one). The file
/// appears whole or not at all.
pub(crate) fn write_thumb(bundle: &Path, pixels: Option<ImageRef<'_>>) -> Result<(), LibraryError> {
    let png = match pixels {
        Some(image) => thumbnail_png(image, THUMB_MAX_PX)?,
        None => thumbnail_png(decode_png(&thumb_source(bundle))?.as_ref(), THUMB_MAX_PX)?,
    };
    write_in_bundle(bundle, THUMB_FILE, &png)
}

struct Job {
    id: String,
    bundle: PathBuf,
    pixels: Option<Image>,
}

#[derive(Default)]
struct Pending {
    count: Mutex<usize>,
    idle: Condvar,
}

/// One background thread that makes thumbnails in the order they were asked
/// for. Dropping it finishes the queue first.
pub(crate) struct ThumbWorker {
    sender: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    pending: Arc<Pending>,
}

impl ThumbWorker {
    pub fn start(listener: Option<Listener>) -> Self {
        let (sender, receiver) = channel::<Job>();
        let pending = Arc::new(Pending::default());
        let shared = Arc::clone(&pending);
        let thread = std::thread::Builder::new()
            .name("showoff-thumbs".into())
            .spawn(move || run(receiver, shared, listener))
            .map_err(|e| log::error!("cannot start the thumbnail thread: {e}"))
            .ok();
        Self {
            sender: Some(sender),
            thread,
            pending,
        }
    }

    /// Queues a thumbnail. Returns at once.
    pub fn queue(&self, id: String, bundle: PathBuf, pixels: Option<Image>) {
        let (Some(sender), Some(_)) = (&self.sender, &self.thread) else {
            return;
        };
        *self
            .pending
            .count
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        if sender.send(Job { id, bundle, pixels }).is_err() {
            *self
                .pending
                .count
                .lock()
                .unwrap_or_else(PoisonError::into_inner) -= 1;
        }
    }

    /// Blocks until every queued thumbnail has been made or has failed.
    pub fn wait_idle(&self) {
        let mut count = self
            .pending
            .count
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while *count > 0 {
            count = self
                .pending
                .idle
                .wait(count)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Drop for ThumbWorker {
    fn drop(&mut self) {
        self.sender = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(receiver: Receiver<Job>, pending: Arc<Pending>, listener: Option<Listener>) {
    for job in receiver {
        let outcome = write_thumb(&job.bundle, job.pixels.as_ref().map(Image::as_ref));
        drop(job.pixels);
        let event = match outcome {
            Ok(()) => LibraryEvent::ThumbnailReady { id: job.id },
            Err(e) => {
                log::warn!("thumbnail for {} failed: {e}", job.id);
                LibraryEvent::ThumbnailFailed {
                    id: job.id,
                    message: e.to_string(),
                }
            }
        };
        if let Some(listener) = &listener {
            listener(event);
        }
        // After the listener, so `wait_idle` returning means every event
        // has been delivered.
        let mut count = pending.count.lock().unwrap_or_else(PoisonError::into_inner);
        *count = count.saturating_sub(1);
        pending.idle.notify_all();
    }
}
