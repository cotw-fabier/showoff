//! After a crash: turn an unfinished, fragmented recording into a plain MP4.
//! Also posters, and a whole-file check used by the examples and tests.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::av;
use crate::{RecordError, Rgba};

/// What [`recover`] made of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    /// The file, rewritten in place. Untouched when nothing was readable.
    pub path: PathBuf,
    /// Duration of what was kept; zero when nothing was readable.
    pub duration: Duration,
    /// Video frames kept.
    pub frames: u64,
    /// Audio tracks with something in them.
    pub audio_tracks: u32,
    /// Samples the file listed but that were not kept.
    pub skipped: u64,
    /// Why reading stopped, when it stopped on an error rather than at the
    /// end of what the file describes.
    pub read_error: Option<String>,
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

/// Rewrites an unfinished recording as a plain MP4: every sample the file
/// still describes is copied (no re-encoding), video ends at its last
/// readable frame and audio is cut there too. A cut fragment can claim more
/// than it holds, so the length comes from the samples copied, not from the
/// file's own duration.
///
/// The result replaces `mp4` only once it is complete (written next to it,
/// then renamed). When nothing is readable (killed before the first 0.25 s
/// fragment), `mp4` is left as it is and `duration` is zero.
///
/// # Errors
/// [`RecordError::Read`] if the file cannot be read or rewritten;
/// [`RecordError::Io`] if the rename fails.
pub fn recover(mp4: &Path) -> Result<Recovered, RecordError> {
    let tmp = sibling(mp4, ".recovering.mp4");
    let empty = Recovered {
        path: mp4.to_path_buf(),
        duration: Duration::ZERO,
        frames: 0,
        audio_tracks: 0,
        skipped: 0,
        read_error: None,
    };
    let r = av::remux(mp4, &tmp);
    sweep_intermediates(&tmp);
    let r = match r {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            // A file with no `moov` yet (killed in its first 0.25 s) has
            // nothing to recover; that is not a failure.
            if !has_moov(mp4) {
                return Ok(Recovered {
                    read_error: Some(e),
                    ..empty
                });
            }
            return Err(RecordError::Read(e));
        }
    };
    if r.video_frames == 0 {
        let _ = std::fs::remove_file(&tmp);
        return Ok(Recovered {
            read_error: r.read_error,
            skipped: r.skipped,
            ..empty
        });
    }
    std::fs::rename(&tmp, mp4).map_err(|e| RecordError::Io(e.to_string()))?;
    Ok(Recovered {
        path: mp4.to_path_buf(),
        duration: Duration::from_nanos(u64::try_from(r.video_end_ns).unwrap_or(0)),
        frames: r.video_frames,
        audio_tracks: r.audio_tracks,
        skipped: r.skipped,
        read_error: r.read_error,
    })
}

/// Removes `<tmp>.sb-*` files AVFoundation may leave next to an output.
fn sweep_intermediates(tmp: &Path) {
    let (Some(dir), Some(name)) = (tmp.parent(), tmp.file_name()) else {
        return;
    };
    let mut prefix = name.to_os_string();
    prefix.push(".sb-");
    let prefix = prefix.to_string_lossy().into_owned();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// Whether the file has a top-level `moov` box: without one there is no
/// track to read. Walks the top-level boxes only (a few reads).
fn has_moov(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let mut pos = 0u64;
    let mut header = [0u8; 16];
    while pos + 8 <= len {
        if f.seek(SeekFrom::Start(pos)).is_err() || f.read_exact(&mut header[..8]).is_err() {
            return false;
        }
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let kind = &header[4..8];
        if kind == b"moov" {
            return true;
        }
        let size = match size32 {
            // Extends to the end of the file.
            0 => return false,
            1 => {
                if f.read_exact(&mut header[8..16]).is_err() {
                    return false;
                }
                let mut b = [0u8; 8];
                b.copy_from_slice(&header[8..16]);
                u64::from_be_bytes(b)
            }
            n => u64::from(n),
        };
        if size < 8 {
            return false;
        }
        pos = pos.saturating_add(size);
    }
    false
}

/// The video frame at `at` (the first frame at or after it), full size.
///
/// # Errors
/// [`RecordError::Read`] if the file has no frame there.
pub fn poster(mp4: &Path, at: Duration) -> Result<Rgba, RecordError> {
    poster_sized(mp4, at, None)
}

/// [`poster`] scaled to fit `max_px` on its longer side (never scaled up),
/// for thumbnails. Scaling is done by the decoder.
///
/// # Errors
/// As [`poster`].
pub fn poster_sized(mp4: &Path, at: Duration, max_px: Option<u32>) -> Result<Rgba, RecordError> {
    let at_ns = i64::try_from(at.as_nanos()).unwrap_or(i64::MAX);
    let f = av::decode_frame(mp4, at_ns, max_px).map_err(RecordError::Read)?;
    Ok(Rgba {
        width: f.width,
        height: f.height,
        data: f.rgba,
    })
}

/// What [`verify`] found by decoding a whole file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    /// Video frames decoded.
    pub frames: u64,
    /// Time of the first video frame (zero for our recordings).
    pub first_frame: Duration,
    /// End of the last video frame.
    pub video_end: Duration,
    /// End of each audio track, in file order.
    pub audio_ends: Vec<Duration>,
    /// Video size.
    pub width_px: u32,
    /// Video size.
    pub height_px: u32,
    /// The decoder's error, if decoding stopped on one.
    pub error: Option<String>,
}

fn dur(ns: i64) -> Duration {
    Duration::from_nanos(u64::try_from(ns).unwrap_or(0))
}

/// Decodes every video frame and reads every audio sample of `mp4`.
///
/// # Errors
/// [`RecordError::Read`] if the file cannot be opened.
pub fn verify(mp4: &Path) -> Result<Verified, RecordError> {
    let p = av::probe(mp4).map_err(RecordError::Read)?;
    Ok(Verified {
        frames: p.video_frames,
        first_frame: dur(p.video_first_ns.unwrap_or(0)),
        video_end: dur(p.video_end_ns),
        audio_ends: p.audio_tracks.into_iter().map(dur).collect(),
        width_px: p.width,
        height_px: p.height,
        error: p.decode_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn boxed(kind: &[u8; 4], body: usize) -> Vec<u8> {
        let mut v = u32::try_from(body + 8).unwrap_or(0).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend(std::iter::repeat_n(0u8, body));
        v
    }

    #[test]
    fn finds_moov_among_top_level_boxes() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let p = dir.path().join("a.mp4");
        let mut bytes = boxed(b"ftyp", 12);
        bytes.extend(boxed(b"mdat", 1000));
        let write = |b: &[u8]| {
            let mut f = std::fs::File::create(&p).unwrap_or_else(|e| panic!("{e}"));
            f.write_all(b).unwrap_or_else(|e| panic!("{e}"));
        };
        write(&bytes);
        assert!(!has_moov(&p), "no moov yet");
        bytes.extend(boxed(b"moov", 40));
        write(&bytes);
        assert!(has_moov(&p));
        // A cut-off mdat whose size runs past the end hides nothing after it.
        let mut cut = boxed(b"ftyp", 12);
        cut.extend_from_slice(&5000u32.to_be_bytes());
        cut.extend_from_slice(b"mdat");
        write(&cut);
        assert!(!has_moov(&p));
    }

    #[test]
    fn recovering_a_file_without_moov_keeps_it() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let p = dir.path().join("b.mp4");
        let mut bytes = boxed(b"ftyp", 12);
        bytes.extend(boxed(b"mdat", 64));
        std::fs::write(&p, &bytes).unwrap_or_else(|e| panic!("{e}"));
        let r = recover(&p).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r.duration, Duration::ZERO);
        assert_eq!(r.frames, 0);
        assert_eq!(std::fs::read(&p).ok(), Some(bytes));
    }
}
