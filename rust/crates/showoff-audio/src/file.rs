//! AAC files through ExtAudioFile: the mic recorder's writer and a decoder
//! to 48 kHz mono f32 (used by the alignment check and the tests).
//!
//! ExtAudioFile converts from our client format (f32 mono at the device's
//! rate) to AAC 48 kHz mono, sample rate conversion included, and records
//! the encoder's priming in the file, so AVFoundation (and ExtAudioFile on
//! read) start at the first sample we wrote (checked in the tests).

use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use crate::AudioError;
use crate::sys::{self, AudioStreamBasicDescription};

fn status(st: sys::OSStatus, what: &'static str) -> Result<(), AudioError> {
    if st == 0 {
        Ok(())
    } else {
        Err(AudioError::CoreAudio { what, status: st })
    }
}

/// A CFURL for `path`, released on drop.
struct Url(sys::CFURLRef);

impl Url {
    fn new(path: &Path) -> Result<Self, AudioError> {
        let bytes = path.as_os_str().as_bytes();
        // SAFETY: `bytes` is valid for `len` bytes; a null allocator is the
        // default one.
        let url = unsafe {
            sys::CFURLCreateFromFileSystemRepresentation(
                ptr::null(),
                bytes.as_ptr(),
                bytes.len() as sys::CFIndex,
                0,
            )
        };
        if url.is_null() {
            return Err(AudioError::File(format!("bad path {}", path.display())));
        }
        Ok(Self(url))
    }
}

impl Drop for Url {
    fn drop(&mut self) {
        // SAFETY: we own the one reference CFURLCreate... returned.
        unsafe { sys::CFRelease(self.0) };
    }
}

/// Packed f32 linear PCM.
pub(crate) fn f32_format(rate: f64, channels: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: sys::kAudioFormatLinearPCM,
        mFormatFlags: sys::kAudioFormatFlagIsFloat | sys::kAudioFormatFlagIsPacked,
        mBytesPerPacket: 4 * channels,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4 * channels,
        mChannelsPerFrame: channels,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

fn set_client_format(file: sys::ExtAudioFileRef, rate: f64) -> Result<(), AudioError> {
    let client = f32_format(rate, 1);
    // SAFETY: `client` is a valid ASBD of the given size; `file` is open.
    status(
        unsafe {
            sys::ExtAudioFileSetProperty(
                file,
                sys::kExtAudioFileProperty_ClientDataFormat,
                size_of::<AudioStreamBasicDescription>() as u32,
                (&client as *const AudioStreamBasicDescription).cast(),
            )
        },
        "set the client format",
    )
}

/// Writes mono f32 at `client_rate` as AAC 48 kHz mono to an `.m4a` file.
pub(crate) struct AacWriter {
    file: sys::ExtAudioFileRef,
}

// SAFETY: an ExtAudioFileRef may be used from any thread, one at a time;
// `AacWriter` is only ever used by its owner.
unsafe impl Send for AacWriter {}

impl AacWriter {
    /// Creates (or replaces) `path`.
    pub(crate) fn create(path: &Path, client_rate: f64) -> Result<Self, AudioError> {
        let url = Url::new(path)?;
        let aac = AudioStreamBasicDescription {
            mSampleRate: 48_000.0,
            mFormatID: sys::kAudioFormatMPEG4AAC,
            mChannelsPerFrame: 1,
            ..Default::default()
        };
        let mut file: sys::ExtAudioFileRef = ptr::null_mut();
        // SAFETY: `url` is a valid CFURL, `aac` a valid ASBD, `file` a valid
        // out pointer; a null channel layout means mono's default.
        status(
            unsafe {
                sys::ExtAudioFileCreateWithURL(
                    url.0,
                    sys::kAudioFileM4AType,
                    &aac,
                    ptr::null(),
                    sys::kAudioFileFlags_EraseFile,
                    &mut file,
                )
            },
            "create the AAC file",
        )?;
        let me = Self { file };
        set_client_format(me.file, client_rate)?;
        Ok(me)
    }

    /// Appends mono samples.
    pub(crate) fn write(&mut self, mono: &[f32]) -> Result<(), AudioError> {
        for chunk in mono.chunks(4096) {
            let list = sys::AudioBufferList {
                mNumberBuffers: 1,
                mBuffers: [sys::AudioBuffer {
                    mNumberChannels: 1,
                    mDataByteSize: (chunk.len() * 4) as u32,
                    mData: chunk.as_ptr() as *mut std::ffi::c_void,
                }],
            };
            // SAFETY: `list` describes `chunk.len()` valid f32 frames in the
            // client format; ExtAudioFileWrite only reads them.
            status(
                unsafe { sys::ExtAudioFileWrite(self.file, chunk.len() as u32, &list) },
                "write the AAC file",
            )?;
        }
        Ok(())
    }

    /// Flushes the encoder and closes the file.
    pub(crate) fn finish(mut self) -> Result<(), AudioError> {
        let f = std::mem::replace(&mut self.file, ptr::null_mut());
        // SAFETY: `f` is open and not used again.
        status(
            unsafe { sys::ExtAudioFileDispose(f) },
            "finish the AAC file",
        )
    }
}

impl Drop for AacWriter {
    fn drop(&mut self) {
        if !self.file.is_null() {
            // SAFETY: still open, not used again.
            unsafe { sys::ExtAudioFileDispose(self.file) };
        }
    }
}

/// Decodes any file ExtAudioFile reads (AAC, WAV, ...) to 48 kHz mono f32.
/// The encoder's priming is skipped, so sample 0 is the first sample that
/// was written.
pub fn decode_mono_48k(path: &Path) -> Result<Vec<f32>, AudioError> {
    let url = Url::new(path)?;
    let mut file: sys::ExtAudioFileRef = ptr::null_mut();
    // SAFETY: valid CFURL and out pointer.
    status(
        unsafe { sys::ExtAudioFileOpenURL(url.0, &mut file) },
        "open the audio file",
    )?;
    struct Close(sys::ExtAudioFileRef);
    impl Drop for Close {
        fn drop(&mut self) {
            // SAFETY: open, not used after this.
            unsafe { sys::ExtAudioFileDispose(self.0) };
        }
    }
    let file = Close(file);
    set_client_format(file.0, 48_000.0)?;
    let mut out = Vec::new();
    let mut buf = vec![0.0f32; 8192];
    loop {
        let mut frames = buf.len() as u32;
        let mut list = sys::AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [sys::AudioBuffer {
                mNumberChannels: 1,
                mDataByteSize: (buf.len() * 4) as u32,
                mData: buf.as_mut_ptr().cast(),
            }],
        };
        // SAFETY: `list` points at `buf`, writable for `frames` mono f32.
        status(
            unsafe { sys::ExtAudioFileRead(file.0, &mut frames, &mut list) },
            "read the audio file",
        )?;
        if frames == 0 {
            break;
        }
        out.extend_from_slice(&buf[..(frames as usize).min(buf.len())]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe;

    /// Writes silence, a chirp at a known frame, silence, through the AAC
    /// writer at `client_rate`, decodes, and finds the chirp: the file's
    /// frame 0 must be the first sample written (priming and resampler
    /// delay compensated).
    fn round_trip(client_rate: f64) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("t.m4a");
        let at_s = 0.75;
        let c_client = probe::chirp(
            client_rate,
            (client_rate * 0.1) as usize,
            300.0,
            3000.0,
            0.3,
        );
        let mut sig = vec![0.0f32; (client_rate * 2.0) as usize];
        let at = (client_rate * at_s) as usize;
        sig[at..at + c_client.len()].copy_from_slice(&c_client);
        let mut w = AacWriter::create(&path, client_rate).expect("create");
        for chunk in sig.chunks(1000) {
            w.write(chunk).expect("write");
        }
        w.finish().expect("finish");
        let out = decode_mono_48k(&path).expect("decode");
        let len_err = out.len() as i64 - 96_000;
        assert!(
            len_err.abs() <= 2,
            "decoded {} frames, wrote 2 s",
            out.len()
        );
        let c48 = probe::chirp(48_000.0, 4800, 300.0, 3000.0, 0.3);
        let f = probe::find(&out, &c48, 30_000, 42_000).expect("found");
        let want = at_s * 48_000.0;
        println!(
            "client {client_rate} Hz: chirp at {:.2} (want {want}), score {:.3}",
            f.index, f.score
        );
        assert!(f.score > 0.9, "{f:?}");
        assert!((f.index - want).abs() < 2.0, "{f:?}, want {want}");
    }

    #[test]
    fn aac_round_trip_keeps_frame_zero_48k() {
        round_trip(48_000.0);
    }

    #[test]
    fn aac_round_trip_keeps_frame_zero_16k() {
        round_trip(16_000.0);
    }

    #[test]
    fn aac_round_trip_keeps_frame_zero_44k1() {
        round_trip(44_100.0);
    }
}
