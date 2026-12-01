//! Hand-declared CoreMedia, CoreFoundation and mach calls, behind safe
//! wrappers.
//!
//! Everything `unsafe` in this crate that is not AVFoundation lives here
//! (AVFoundation is in `av.rs`). Declarations follow the macOS 26 SDK headers
//! (`CMSampleBuffer.h`, `CMBlockBuffer.h`, `CMFormatDescription.h`,
//! `CoreAudioBaseTypes.h`, `mach_time.h`).

use std::ffi::c_void;
use std::path::Path;
use std::sync::OnceLock;

type OSStatus = i32;
type CFTypeRef = *const c_void;
/// `CMSampleBufferRef`, `CMBlockBufferRef`, `CMFormatDescriptionRef`.
type CMRef = *mut c_void;

/// `CMTime`, laid out as in `CMTime.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CMTime {
    pub value: i64,
    pub timescale: i32,
    pub flags: u32,
    pub epoch: i64,
}

const K_CMTIME_FLAGS_VALID: u32 = 1;

impl CMTime {
    /// A valid time of `ns` nanoseconds (timescale 1e9, as ScreenCaptureKit
    /// stamps its buffers).
    pub(crate) const fn from_ns(ns: i64) -> Self {
        Self {
            value: ns,
            timescale: 1_000_000_000,
            flags: K_CMTIME_FLAGS_VALID,
            epoch: 0,
        }
    }

    /// Nanoseconds, `None` for an invalid or indefinite time.
    pub(crate) fn to_ns(self) -> Option<i64> {
        if self.flags & K_CMTIME_FLAGS_VALID == 0 || self.timescale <= 0 {
            return None;
        }
        let ns = i128::from(self.value) * 1_000_000_000 / i128::from(self.timescale);
        i64::try_from(ns).ok()
    }
}

/// `CMSampleTimingInfo`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct CMSampleTimingInfo {
    duration: CMTime,
    pts: CMTime,
    dts: CMTime,
}

/// `AudioStreamBasicDescription`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Asbd {
    pub sample_rate: f64,
    pub format_id: u32,
    pub format_flags: u32,
    pub bytes_per_packet: u32,
    pub frames_per_packet: u32,
    pub bytes_per_frame: u32,
    pub channels_per_frame: u32,
    pub bits_per_channel: u32,
    pub reserved: u32,
}

pub(crate) const K_AUDIO_FORMAT_LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;
const K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED: u32 = 1 << 5;
const K_CM_BLOCK_BUFFER_ASSURE_MEMORY_NOW: u32 = 1 << 0;

impl Asbd {
    /// Interleaved 32-bit float PCM.
    pub(crate) const fn float_interleaved(sample_rate: f64, channels: u32) -> Self {
        Self {
            sample_rate,
            format_id: K_AUDIO_FORMAT_LINEAR_PCM,
            format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT | K_AUDIO_FORMAT_FLAG_IS_PACKED,
            bytes_per_packet: 4 * channels,
            frames_per_packet: 1,
            bytes_per_frame: 4 * channels,
            channels_per_frame: channels,
            bits_per_channel: 32,
            reserved: 0,
        }
    }

    /// Non-interleaved 32-bit float PCM, one buffer per channel: what
    /// ScreenCaptureKit delivers for system audio.
    pub(crate) const fn float_planar(sample_rate: f64, channels: u32) -> Self {
        Self {
            sample_rate,
            format_id: K_AUDIO_FORMAT_LINEAR_PCM,
            format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT
                | K_AUDIO_FORMAT_FLAG_IS_PACKED
                | K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED,
            bytes_per_packet: 4,
            frames_per_packet: 1,
            bytes_per_frame: 4,
            channels_per_frame: channels,
            bits_per_channel: 32,
            reserved: 0,
        }
    }

    const fn non_interleaved(&self) -> bool {
        self.format_flags & K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED != 0
    }

    /// Bytes `frames` frames take in one buffer, all channels.
    pub(crate) fn bytes_for(&self, frames: usize) -> usize {
        let per_frame = self.bytes_per_frame as usize;
        if self.non_interleaved() {
            frames * per_frame * self.channels_per_frame as usize
        } else {
            frames * per_frame
        }
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    fn CFRelease(cf: CFTypeRef);
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMSampleBufferGetPresentationTimeStamp(sbuf: CMRef) -> CMTime;
    fn CMSampleBufferGetDuration(sbuf: CMRef) -> CMTime;
    fn CMSampleBufferGetNumSamples(sbuf: CMRef) -> isize;
    fn CMSampleBufferGetFormatDescription(sbuf: CMRef) -> CMRef;
    #[cfg(test)]
    fn CMSampleBufferGetDataBuffer(sbuf: CMRef) -> CMRef;
    fn CMSampleBufferGetTotalSampleSize(sbuf: CMRef) -> usize;
    fn CMSampleBufferDataIsReady(sbuf: CMRef) -> u8;
    fn CMSampleBufferGetSampleTimingInfo(
        sbuf: CMRef,
        index: isize,
        out: *mut CMSampleTimingInfo,
    ) -> OSStatus;
    fn CMSampleBufferCreateCopyWithNewTiming(
        alloc: CFTypeRef,
        original: CMRef,
        count: isize,
        timing: *const CMSampleTimingInfo,
        out: *mut CMRef,
    ) -> OSStatus;
    fn CMAudioFormatDescriptionGetStreamBasicDescription(desc: CMRef) -> *const Asbd;
    fn CMAudioFormatDescriptionCreate(
        alloc: CFTypeRef,
        asbd: *const Asbd,
        layout_size: usize,
        layout: *const c_void,
        cookie_size: usize,
        cookie: *const c_void,
        extensions: CFTypeRef,
        out: *mut CMRef,
    ) -> OSStatus;
    fn CMFormatDescriptionGetMediaType(desc: CMRef) -> u32;
    fn CMBlockBufferCreateWithMemoryBlock(
        alloc: CFTypeRef,
        memory: *mut c_void,
        block_length: usize,
        block_allocator: CFTypeRef,
        custom_source: *const c_void,
        offset: usize,
        data_length: usize,
        flags: u32,
        out: *mut CMRef,
    ) -> OSStatus;
    fn CMBlockBufferReplaceDataBytes(
        source: *const c_void,
        dest: CMRef,
        offset: usize,
        length: usize,
    ) -> OSStatus;
    fn CMBlockBufferFillDataBytes(fill: u8, dest: CMRef, offset: usize, length: usize) -> OSStatus;
    #[cfg(test)]
    fn CMBlockBufferGetDataLength(bb: CMRef) -> usize;
    #[cfg(test)]
    fn CMBlockBufferCopyDataBytes(
        bb: CMRef,
        offset: usize,
        length: usize,
        dest: *mut c_void,
    ) -> OSStatus;
    fn CMAudioSampleBufferCreateReadyWithPacketDescriptions(
        alloc: CFTypeRef,
        data: CMRef,
        format: CMRef,
        num_samples: isize,
        pts: CMTime,
        packet_descriptions: *const c_void,
        out: *mut CMRef,
    ) -> OSStatus;
}

#[repr(C)]
#[derive(Default)]
struct MachTimebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    safe fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut MachTimebase) -> i32;
}

/// Host time (`mach_absolute_time`) in nanoseconds: the clock
/// ScreenCaptureKit stamps samples with, and the input track's clock.
pub(crate) fn host_ns() -> u64 {
    static TB: OnceLock<(u32, u32)> = OnceLock::new();
    let (numer, denom) = *TB.get_or_init(|| {
        let mut tb = MachTimebase::default();
        // SAFETY: `tb` is a valid out pointer for the duration of the call.
        let err = unsafe { mach_timebase_info(&raw mut tb) };
        if err != 0 || tb.denom == 0 {
            (1, 1)
        } else {
            (tb.numer, tb.denom)
        }
    });
    let ns = u128::from(mach_absolute_time()) * u128::from(numer) / u128::from(denom);
    u64::try_from(ns).unwrap_or(u64::MAX)
}

/// Bytes free for an unprivileged user on the volume holding `path`.
pub(crate) fn free_bytes(path: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    // SAFETY: `statvfs` is plain old data, so all-zero is a valid value.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a NUL-terminated path and `st` a valid out pointer.
    let rc = unsafe { libc::statvfs(c.as_ptr(), &raw mut st) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(u64::from(st.f_bavail).saturating_mul(st.f_frsize))
}

/// An owned (+1) `CMSampleBufferRef`.
///
/// CoreMedia sample buffers are immutable once made ready and are
/// thread-safe to retain, release and read; AVFoundation takes them from any
/// thread. That is what makes `Send` sound.
pub(crate) struct Sample(CMRef);

// SAFETY: see the type's documentation; the pointer is only ever retained,
// released, read, or handed to AVFoundation, all thread-safe.
unsafe impl Send for Sample {}

impl Sample {
    /// Retains a borrowed sample buffer.
    ///
    /// # Safety
    /// `ptr` must be a live `CMSampleBufferRef`.
    pub(crate) unsafe fn retain(ptr: *mut c_void) -> Option<Self> {
        if ptr.is_null() {
            return None;
        }
        // SAFETY: the caller guarantees `ptr` is a live CF object.
        let p = unsafe { CFRetain(ptr.cast_const()) };
        Some(Self(p.cast_mut()))
    }

    /// Retains a sample buffer handed over by ScreenCaptureKit.
    pub(crate) fn from_sck(sb: &screencapturekit::cm::CMSampleBuffer) -> Option<Self> {
        // SAFETY: the crate's wrapper holds a live CMSampleBufferRef for as
        // long as `sb` is borrowed; we take our own retain on it.
        unsafe { Self::retain(sb.as_ptr()) }
    }

    /// Adopts a +1 reference.
    ///
    /// # Safety
    /// `ptr` must be a `CMSampleBufferRef` whose one retain the caller gives
    /// up.
    pub(crate) unsafe fn adopt(ptr: *mut c_void) -> Option<Self> {
        (!ptr.is_null()).then_some(Self(ptr))
    }

    /// The raw `CMSampleBufferRef`, borrowed for as long as `self` lives.
    pub(crate) const fn as_ptr(&self) -> *mut c_void {
        self.0
    }

    /// Presentation time stamp in nanoseconds.
    pub(crate) fn pts_ns(&self) -> Option<i64> {
        // SAFETY: `self.0` is a live sample buffer.
        unsafe { CMSampleBufferGetPresentationTimeStamp(self.0) }.to_ns()
    }

    /// Duration in nanoseconds; `None` when the buffer carries none.
    pub(crate) fn duration_ns(&self) -> Option<i64> {
        // SAFETY: `self.0` is a live sample buffer.
        unsafe { CMSampleBufferGetDuration(self.0) }.to_ns()
    }

    /// Number of samples (audio frames, or 1 for a video frame).
    pub(crate) fn num_samples(&self) -> usize {
        // SAFETY: `self.0` is a live sample buffer.
        let n = unsafe { CMSampleBufferGetNumSamples(self.0) };
        usize::try_from(n).unwrap_or(0)
    }

    /// Bytes of media data.
    pub(crate) fn total_size(&self) -> usize {
        // SAFETY: `self.0` is a live sample buffer.
        unsafe { CMSampleBufferGetTotalSampleSize(self.0) }
    }

    /// Whether the media data is present.
    pub(crate) fn data_ready(&self) -> bool {
        // SAFETY: `self.0` is a live sample buffer.
        unsafe { CMSampleBufferDataIsReady(self.0) != 0 }
    }

    /// The audio format, for an audio buffer.
    pub(crate) fn asbd(&self) -> Option<Asbd> {
        // SAFETY: `self.0` is a live sample buffer; the format description
        // is borrowed from it (Get rule) and null-checked; the ASBD pointer
        // it returns is valid while the description lives and is copied out.
        unsafe {
            let desc = CMSampleBufferGetFormatDescription(self.0);
            if desc.is_null() || CMFormatDescriptionGetMediaType(desc) != MEDIA_TYPE_AUDIO {
                return None;
            }
            let p = CMAudioFormatDescriptionGetStreamBasicDescription(desc);
            if p.is_null() { None } else { Some(*p) }
        }
    }

    /// The format description, retained, to build silence in the same
    /// format.
    pub(crate) fn format(&self) -> Option<Format> {
        // SAFETY: borrowed (Get rule) and null-checked, then retained once
        // for the returned owner.
        unsafe {
            let desc = CMSampleBufferGetFormatDescription(self.0);
            if desc.is_null() {
                return None;
            }
            Some(Format(CFRetain(desc.cast_const()).cast_mut()))
        }
    }

    /// The media data, copied out.
    #[cfg(test)]
    pub(crate) fn data(&self) -> Option<Vec<u8>> {
        // SAFETY: `self.0` is a live sample buffer; its block buffer is
        // borrowed (Get rule) and null-checked; `out` has exactly `len`
        // bytes of room for the copy.
        unsafe {
            let bb = CMSampleBufferGetDataBuffer(self.0);
            if bb.is_null() {
                return None;
            }
            let len = CMBlockBufferGetDataLength(bb);
            let mut out = vec![0u8; len];
            let err = CMBlockBufferCopyDataBytes(bb, 0, len, out.as_mut_ptr().cast());
            (err == 0).then_some(out)
        }
    }

    /// A copy whose every timestamp is `pts_ns` (and whose duration is kept);
    /// the media data is shared, not copied.
    pub(crate) fn retimed(&self, pts_ns: i64) -> Option<Self> {
        // SAFETY: `info` is a valid out pointer for one timing entry; the
        // copy is created with one timing entry read from a live local; the
        // result is +1 (Create rule) and adopted exactly once.
        unsafe {
            let mut info = CMSampleTimingInfo {
                duration: CMTime::from_ns(0),
                pts: CMTime::from_ns(0),
                dts: CMTime::from_ns(0),
            };
            if CMSampleBufferGetSampleTimingInfo(self.0, 0, &raw mut info) != 0 {
                return None;
            }
            let shift = pts_ns.checked_sub(info.pts.to_ns()?)?;
            info.pts = CMTime::from_ns(pts_ns);
            if let Some(d) = info.dts.to_ns() {
                info.dts = CMTime::from_ns(d.checked_add(shift)?);
            }
            // A multi-sample (audio) buffer described by a single timing
            // entry needs the per-sample duration, which CoreMedia keeps.
            let mut out: CMRef = std::ptr::null_mut();
            let err = CMSampleBufferCreateCopyWithNewTiming(
                std::ptr::null(),
                self.0,
                1,
                &raw const info,
                &raw mut out,
            );
            if err != 0 {
                return None;
            }
            Self::adopt(out)
        }
    }
}

const MEDIA_TYPE_AUDIO: u32 = u32::from_be_bytes(*b"soun");

impl Drop for Sample {
    fn drop(&mut self) {
        // SAFETY: `self.0` is non-null and carries the retain we own.
        unsafe { CFRelease(self.0.cast_const()) }
    }
}

/// An owned (+1) `CMFormatDescriptionRef` (audio).
pub(crate) struct Format(CMRef);

// SAFETY: format descriptions are immutable CF objects, safe to retain,
// release and read from any thread.
unsafe impl Send for Format {}

impl Format {
    /// An audio format description for `asbd`.
    pub(crate) fn audio(asbd: &Asbd) -> Option<Self> {
        let mut out: CMRef = std::ptr::null_mut();
        // SAFETY: `asbd` is a valid ASBD for the call; no layout, cookie or
        // extensions; `out` receives a +1 reference (Create rule).
        let err = unsafe {
            CMAudioFormatDescriptionCreate(
                std::ptr::null(),
                std::ptr::from_ref(asbd),
                0,
                std::ptr::null(),
                0,
                std::ptr::null(),
                std::ptr::null(),
                &raw mut out,
            )
        };
        (err == 0 && !out.is_null()).then_some(Self(out))
    }

    /// The ASBD of this (audio) format.
    pub(crate) fn asbd(&self) -> Option<Asbd> {
        // SAFETY: `self.0` is a live format description; the returned
        // pointer is valid while it lives and is copied out.
        unsafe {
            if CMFormatDescriptionGetMediaType(self.0) != MEDIA_TYPE_AUDIO {
                return None;
            }
            let p = CMAudioFormatDescriptionGetStreamBasicDescription(self.0);
            if p.is_null() { None } else { Some(*p) }
        }
    }

    /// A ready audio sample buffer of `frames` frames at `pts_ns`, whose
    /// bytes are `bytes` (length must be `asbd.bytes_for(frames)`), or
    /// silence when `bytes` is `None`. Linear PCM only.
    pub(crate) fn audio_buffer(
        &self,
        frames: usize,
        pts_ns: i64,
        bytes: Option<&[u8]>,
    ) -> Option<Sample> {
        let asbd = self.asbd()?;
        if asbd.format_id != K_AUDIO_FORMAT_LINEAR_PCM || frames == 0 {
            return None;
        }
        let len = asbd.bytes_for(frames);
        if len == 0 || bytes.is_some_and(|b| b.len() != len) {
            return None;
        }
        let n = isize::try_from(frames).ok()?;
        // SAFETY: the block buffer is created with CoreMedia allocating
        // `len` bytes now (AssureMemoryNow), then filled within `0..len`
        // from either a fill byte or `bytes`, which has exactly `len` bytes.
        // Both CF objects created here are +1 and released exactly once
        // (the sample buffer retains the block buffer it uses).
        unsafe {
            let mut bb: CMRef = std::ptr::null_mut();
            let err = CMBlockBufferCreateWithMemoryBlock(
                std::ptr::null(),
                std::ptr::null_mut(),
                len,
                std::ptr::null(),
                std::ptr::null(),
                0,
                len,
                K_CM_BLOCK_BUFFER_ASSURE_MEMORY_NOW,
                &raw mut bb,
            );
            if err != 0 || bb.is_null() {
                return None;
            }
            let err = match bytes {
                Some(b) => CMBlockBufferReplaceDataBytes(b.as_ptr().cast(), bb, 0, len),
                None => CMBlockBufferFillDataBytes(0, bb, 0, len),
            };
            if err != 0 {
                CFRelease(bb.cast_const());
                return None;
            }
            let mut sb: CMRef = std::ptr::null_mut();
            let err = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                std::ptr::null(),
                bb,
                self.0,
                n,
                CMTime::from_ns(pts_ns),
                std::ptr::null(),
                &raw mut sb,
            );
            CFRelease(bb.cast_const());
            if err != 0 {
                return None;
            }
            Sample::adopt(sb)
        }
    }
}

impl Clone for Format {
    fn clone(&self) -> Self {
        // SAFETY: `self.0` is a live CF object; one more retain for the
        // clone, released by its Drop.
        Self(unsafe { CFRetain(self.0.cast_const()) }.cast_mut())
    }
}

impl Drop for Format {
    fn drop(&mut self) {
        // SAFETY: non-null, and we own one retain.
        unsafe { CFRelease(self.0.cast_const()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmtime_round_trips_nanoseconds() {
        let t = CMTime::from_ns(1_234_567_890);
        assert_eq!(t.to_ns(), Some(1_234_567_890));
        let t = CMTime {
            value: 48_000,
            timescale: 48_000,
            flags: 1,
            epoch: 0,
        };
        assert_eq!(t.to_ns(), Some(1_000_000_000));
        let invalid = CMTime {
            value: 1,
            timescale: 1,
            flags: 0,
            epoch: 0,
        };
        assert_eq!(invalid.to_ns(), None);
    }

    #[test]
    fn host_clock_moves_forward() {
        let a = host_ns();
        let b = host_ns();
        assert!(b >= a && a > 0);
    }

    #[test]
    fn silence_and_pcm_buffers_have_the_right_shape() {
        let asbd = Asbd::float_interleaved(48_000.0, 2);
        let Some(fmt) = Format::audio(&asbd) else {
            panic!("format description");
        };
        let Some(s) = fmt.audio_buffer(480, 1_000_000, None) else {
            panic!("silence buffer");
        };
        assert_eq!(s.num_samples(), 480);
        assert_eq!(s.pts_ns(), Some(1_000_000));
        assert_eq!(s.duration_ns(), Some(10_000_000));
        assert_eq!(s.data().map(|d| d.len()), Some(480 * 8));
        assert!(s.data().is_some_and(|d| d.iter().all(|b| *b == 0)));

        let pcm: Vec<u8> = (0..480 * 2)
            .flat_map(|i| (i as f32 / 1000.0).to_le_bytes())
            .collect();
        let Some(p) = fmt.audio_buffer(480, 0, Some(&pcm)) else {
            panic!("pcm buffer");
        };
        assert_eq!(p.data().as_deref(), Some(pcm.as_slice()));
        let Some(r) = p.retimed(5_000_000) else {
            panic!("retimed");
        };
        assert_eq!(r.pts_ns(), Some(5_000_000));
        assert_eq!(r.num_samples(), 480);
        assert!(fmt.audio_buffer(480, 0, Some(&pcm[..10])).is_none());
    }

    #[test]
    fn planar_silence_matches_screencapturekit_layout() {
        let asbd = Asbd::float_planar(48_000.0, 2);
        // Flags measured on ScreenCaptureKit's system audio: 41.
        assert_eq!(asbd.format_flags, 41);
        let Some(fmt) = Format::audio(&asbd) else {
            panic!("format description");
        };
        let Some(s) = fmt.audio_buffer(1024, 0, None) else {
            panic!("planar silence");
        };
        assert_eq!(s.num_samples(), 1024);
        assert_eq!(s.data().map(|d| d.len()), Some(1024 * 4 * 2));
    }

    #[test]
    fn free_bytes_reads_the_volume() {
        let free = free_bytes(Path::new("/"));
        assert!(free.is_ok_and(|b| b > 0));
    }
}
