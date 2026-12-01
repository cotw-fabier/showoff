//! The editor's audio output: the system default output device, fed from a
//! play-ahead ring, whose played-frame count is the preview's master clock
//! (wave 20261130221546 decision 8).
//!
//! The design is upstream FilmCraft's (`ui-egui/src/audio.rs`,
//! `play_ahead.rs`): a filler thread pulls the mix from a closure and keeps
//! a ring about 0.2 s ahead of the device; the device callback only copies
//! samples out of the ring. The device is CoreAudio's *default output unit*,
//! which follows the system default output when it changes and converts
//! from our sample rate to the device's, so the source is always pulled at
//! [`Output::sample_rate`].
//!
//! # The clock
//!
//! Each device callback records how many source frames were taken before
//! it (`base`), how many it took (`frames`) and the host time its first
//! sample reaches the speaker (the callback's output time stamp plus the
//! device's latency and safety offset). [`Output::played_frames`]
//! extrapolates from the latest record at the sample rate, clamped to what
//! was handed over and never going backwards. Silence written because the
//! ring was empty (an underrun, a seek) is not counted, so a video that
//! follows the clock waits instead of running ahead of the sound.

use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use parking_lot::Mutex;

use crate::sys::{self, AudioObjectID, AudioObjectPropertyAddress};
use crate::{AudioError, device, host_ticks_to_ns, host_time_ns};

/// How the output pulls its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputConfig {
    /// Rate the source is pulled at, Hz (the device converts). 48000 by
    /// default, the engine's sequence rate.
    pub sample_rate: u32,
    /// Interleaved channels the source fills. 2 by default.
    pub channels: u16,
    /// How far the ring runs ahead of the device, ms. 200 by default
    /// (upstream's figure). An edit is heard at most this late.
    pub ahead_ms: u32,
    /// Start paused: the ring fills, nothing plays until
    /// [`Output::resume`].
    pub start_paused: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            ahead_ms: 200,
            start_paused: false,
        }
    }
}

impl OutputConfig {
    fn validate(&self) -> Result<(), AudioError> {
        if !(8_000..=192_000).contains(&self.sample_rate) {
            return Err(AudioError::InvalidConfig(
                "sample rate outside 8 to 192 kHz",
            ));
        }
        if !(1..=8).contains(&self.channels) {
            return Err(AudioError::InvalidConfig("channels outside 1 to 8"));
        }
        if !(20..=2_000).contains(&self.ahead_ms) {
            return Err(AudioError::InvalidConfig("ahead_ms outside 20 to 2000"));
        }
        Ok(())
    }

    /// Frames per chunk the filler asks the source for (about 10 ms).
    fn chunk_frames(&self) -> usize {
        (self.sample_rate as usize / 100).max(64)
    }

    fn ring_samples(&self) -> usize {
        let frames = (self.sample_rate as usize * self.ahead_ms as usize / 1000)
            .max(2 * self.chunk_frames());
        frames * self.channels as usize
    }
}

type Source = Box<dyn FnMut(&mut [f32], u16) + Send>;

/// A fixed ring of interleaved samples. Pushes and pops are whole frames.
struct Ring {
    buf: Vec<f32>,
    head: usize,
    len: usize,
    /// Bumped by every flush; a chunk computed under an older generation
    /// is dropped.
    generation: u64,
}

impl Ring {
    fn new(samples: usize) -> Self {
        Self {
            buf: vec![0.0; samples.max(1)],
            head: 0,
            len: 0,
            generation: 0,
        }
    }

    fn free(&self) -> usize {
        self.buf.len() - self.len
    }

    /// Appends as much of `s` as fits; returns how many samples went in.
    fn push(&mut self, s: &[f32]) -> usize {
        let cap = self.buf.len();
        let n = s.len().min(self.free());
        let tail = (self.head + self.len) % cap;
        let first = n.min(cap - tail);
        self.buf[tail..tail + first].copy_from_slice(&s[..first]);
        self.buf[..n - first].copy_from_slice(&s[first..n]);
        self.len += n;
        n
    }

    /// Moves up to `out.len()` samples out; returns how many.
    fn pop(&mut self, out: &mut [f32]) -> usize {
        let cap = self.buf.len();
        let n = out.len().min(self.len);
        let first = n.min(cap - self.head);
        out[..first].copy_from_slice(&self.buf[self.head..self.head + first]);
        out[first..n].copy_from_slice(&self.buf[..n - first]);
        self.head = (self.head + n) % cap;
        self.len -= n;
        n
    }

    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
        self.generation = self.generation.wrapping_add(1);
    }
}

/// The latest device callback's record, written by the device thread and
/// read by anyone, as a sequence lock over atomics (no blocking on the
/// device thread).
#[derive(Default)]
struct Clock {
    seq: AtomicU64,
    base: AtomicU64,
    out_ns: AtomicU64,
    frames: AtomicU64,
}

impl Clock {
    fn write(&self, base: u64, out_ns: u64, frames: u64) {
        self.seq.fetch_add(1, Ordering::SeqCst);
        self.base.store(base, Ordering::SeqCst);
        self.out_ns.store(out_ns, Ordering::SeqCst);
        self.frames.store(frames, Ordering::SeqCst);
        self.seq.fetch_add(1, Ordering::SeqCst);
    }

    fn read(&self) -> (u64, u64, u64) {
        loop {
            let s0 = self.seq.load(Ordering::SeqCst);
            if s0 % 2 == 1 {
                std::hint::spin_loop();
                continue;
            }
            let v = (
                self.base.load(Ordering::SeqCst),
                self.out_ns.load(Ordering::SeqCst),
                self.frames.load(Ordering::SeqCst),
            );
            if self.seq.load(Ordering::SeqCst) == s0 {
                return v;
            }
        }
    }
}

struct Shared {
    rate: u32,
    channels: u16,
    ring: Mutex<Ring>,
    /// Source frames taken out of the ring by the device side.
    consumed: AtomicU64,
    clock: Clock,
    started: AtomicBool,
    paused: AtomicBool,
    frozen: AtomicU64,
    /// The highest value `played_frames` has returned (it never goes back).
    last: AtomicU64,
    stop: AtomicBool,
    underruns: AtomicU64,
    latency_ns: AtomicU64,
    device_changes: AtomicU64,
}

impl Shared {
    fn new(cfg: &OutputConfig) -> Self {
        Self {
            rate: cfg.sample_rate,
            channels: cfg.channels,
            ring: Mutex::new(Ring::new(cfg.ring_samples())),
            consumed: AtomicU64::new(0),
            clock: Clock::default(),
            started: AtomicBool::new(false),
            paused: AtomicBool::new(cfg.start_paused),
            frozen: AtomicU64::new(0),
            last: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            latency_ns: AtomicU64::new(0),
            device_changes: AtomicU64::new(0),
        }
    }

    /// The device side: fill `out` (interleaved) whose first sample is
    /// handed to the hardware at host time `out_ns`. Never blocks for long:
    /// if the filler holds the ring lock past a short spin, this writes
    /// silence (counted as an underrun) rather than wait.
    fn render(&self, out: &mut [f32], out_ns: u64) {
        if self.paused.load(Ordering::Acquire) || self.stop.load(Ordering::Acquire) {
            out.fill(0.0);
            return;
        }
        let ch = self.channels as usize;
        let whole = out.len() / ch * ch;
        let mut got = 0;
        for _ in 0..256 {
            if let Some(mut ring) = self.ring.try_lock() {
                got = ring.pop(&mut out[..whole]);
                break;
            }
            std::hint::spin_loop();
        }
        out[got..].fill(0.0);
        let frames = (got / ch) as u64;
        if got < whole && self.started.load(Ordering::Relaxed) {
            self.underruns.fetch_add(1, Ordering::Relaxed);
        }
        if frames > 0 {
            self.started.store(true, Ordering::Relaxed);
        }
        let base = self.consumed.fetch_add(frames, Ordering::AcqRel);
        let heard_ns = out_ns.saturating_add(self.latency_ns.load(Ordering::Relaxed));
        self.clock.write(base, heard_ns, frames);
    }

    fn played_at(&self, now_ns: u64) -> u64 {
        if self.paused.load(Ordering::Acquire) {
            return self.frozen.load(Ordering::Acquire);
        }
        let (base, heard_ns, frames) = self.clock.read();
        // Frame `base` is heard at `heard_ns`; the ones before it played
        // back to back before that, the ones after it follow at the rate.
        let dt = now_ns as i128 - heard_ns as i128;
        let p = base as i128 + dt * self.rate as i128 / 1_000_000_000;
        let p = p.clamp(0, (base + frames) as i128) as u64;
        let prev = self.last.fetch_max(p, Ordering::AcqRel);
        p.max(prev)
    }

    /// The latest callback's `(base frame, host ns it is heard)`, or
    /// `None` before the first callback or while paused.
    fn mapping(&self) -> Option<(u64, u64)> {
        if self.paused.load(Ordering::Acquire) || self.clock.seq.load(Ordering::Acquire) == 0 {
            return None;
        }
        let (base, heard_ns, _) = self.clock.read();
        Some((base, heard_ns))
    }

    fn host_ns_of_frame(&self, frame: u64) -> Option<u64> {
        let (base, heard_ns) = self.mapping()?;
        let df = frame as i128 - base as i128;
        let t = heard_ns as i128 + df * 1_000_000_000 / self.rate as i128;
        u64::try_from(t).ok()
    }

    fn frame_at_host_ns(&self, host_ns: u64) -> Option<u64> {
        let (base, heard_ns) = self.mapping()?;
        let dt = host_ns as i128 - heard_ns as i128;
        let f = base as i128 + (dt * self.rate as i128).div_euclid(1_000_000_000);
        Some(f.max(0) as u64)
    }

    fn pause(&self) {
        let p = self.played_at(host_time_ns());
        self.frozen.store(p, Ordering::Release);
        self.last.fetch_max(p, Ordering::AcqRel);
        self.paused.store(true, Ordering::Release);
    }

    fn flush(&self) {
        self.ring.lock().clear();
    }
}

/// Keeps the ring ahead of the device until `stop`.
fn fill(shared: Arc<Shared>, mut source: Source, chunk_frames: usize) {
    let ch = shared.channels;
    let need = chunk_frames * ch as usize;
    let mut buf = vec![0.0f32; need];
    while !shared.stop.load(Ordering::Acquire) {
        let (generation, free) = {
            let ring = shared.ring.lock();
            (ring.generation, ring.free())
        };
        if free < need {
            let idle = if shared.paused.load(Ordering::Relaxed) {
                10
            } else {
                2
            };
            std::thread::sleep(Duration::from_millis(idle));
            continue;
        }
        buf.fill(0.0);
        if catch_unwind(AssertUnwindSafe(|| source(&mut buf, ch))).is_err() {
            // A source that panics plays silence from here on; the device
            // keeps running so the clock behaves like an underrun.
            return;
        }
        let mut ring = shared.ring.lock();
        if ring.generation == generation {
            ring.push(&buf);
        }
    }
}

/// Audio out through the system default output device (or a host clock
/// with [`Output::null`]). Dropping it stops the sound and joins its
/// threads.
pub struct Output {
    shared: Arc<Shared>,
    filler: Option<JoinHandle<()>>,
    backend: Backend,
}

enum Backend {
    Device(DeviceUnit),
    Null(Option<JoinHandle<()>>),
}

impl std::fmt::Debug for Output {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Output")
            .field("null", &self.is_null())
            .field("sample_rate", &self.shared.rate)
            .field("channels", &self.shared.channels)
            .field("played_frames", &self.played_frames())
            .finish()
    }
}

impl Output {
    /// Plays `source` on the default output device at 48 kHz stereo,
    /// starting now. `source(buf, channels)` fills all of `buf`
    /// (interleaved; silence past the end) on the output's filler thread.
    /// [`AudioError::NoOutputDevice`] when there is no device: use
    /// [`Output::null`] then.
    pub fn start(source: impl FnMut(&mut [f32], u16) + Send + 'static) -> Result<Self, AudioError> {
        Self::start_with(OutputConfig::default(), source)
    }

    /// [`Output::start`] with a chosen configuration.
    pub fn start_with(
        cfg: OutputConfig,
        source: impl FnMut(&mut [f32], u16) + Send + 'static,
    ) -> Result<Self, AudioError> {
        cfg.validate()?;
        let device = device::default_output_id().ok_or(AudioError::NoOutputDevice)?;
        let shared = Arc::new(Shared::new(&cfg));
        shared
            .latency_ns
            .store(device::output_latency_ns(device), Ordering::Relaxed);
        let filler = spawn_filler(&shared, Box::new(source), cfg.chunk_frames())?;
        let mut out = Self {
            shared: shared.clone(),
            filler: Some(filler),
            backend: Backend::Null(None),
        };
        // Let the ring take a first chunk so playback does not open on an
        // underrun (bounded: a slow source just starts late).
        for _ in 0..50 {
            if shared.ring.lock().len > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // On error `out` drops here, which stops and joins the filler.
        let unit = DeviceUnit::open(&shared, &cfg)?;
        if !cfg.start_paused {
            unit.start()?;
        }
        out.backend = Backend::Device(unit);
        Ok(out)
    }

    /// No device: a host clock that "plays" `source` at the sample rate,
    /// pulling it at the same pace and dropping the samples. The fallback
    /// when there is no output device (decision 8), and the tests' null
    /// output.
    pub fn null(
        cfg: OutputConfig,
        source: impl FnMut(&mut [f32], u16) + Send + 'static,
    ) -> Result<Self, AudioError> {
        cfg.validate()?;
        let shared = Arc::new(Shared::new(&cfg));
        let filler = spawn_filler(&shared, Box::new(source), cfg.chunk_frames())?;
        let mut out = Self {
            shared: shared.clone(),
            filler: Some(filler),
            backend: Backend::Null(None),
        };
        let chunk = cfg.chunk_frames();
        let tick = std::thread::Builder::new()
            .name("showoff-audio-null".into())
            .spawn(move || null_device(shared, chunk))
            .map_err(|_| AudioError::InvalidConfig("cannot start the null output thread"))?;
        out.backend = Backend::Null(Some(tick));
        Ok(out)
    }

    /// Source frames heard so far: the master clock. Frozen while paused;
    /// never goes backwards; not reset by [`Output::flush`].
    pub fn played_frames(&self) -> u64 {
        self.shared.played_at(host_time_ns())
    }

    /// From handing a buffer to the device to hearing it, ns (the output
    /// device's latency, safety offset and stream latency; 0 for the null
    /// output). Already included in [`Output::played_frames`],
    /// [`Output::host_ns_of_frame`] and [`Output::frame_at_host_ns`].
    pub fn output_latency_ns(&self) -> u64 {
        self.shared.latency_ns.load(Ordering::Relaxed)
    }

    /// When source frame `frame` is (or was) heard, host ns (the clock of
    /// [`crate::host_time_ns`] and of [`crate::MicRecorder`]'s stamps).
    /// Extrapolated from the latest device callback at the sample rate, so
    /// it holds while playback runs on without a pause or an underrun
    /// between now and that frame. `None` before the first callback and
    /// while paused.
    pub fn host_ns_of_frame(&self, frame: u64) -> Option<u64> {
        self.shared.host_ns_of_frame(frame)
    }

    /// The source frame heard at `host_ns`: the inverse of
    /// [`Output::host_ns_of_frame`], with the same validity. Not clamped
    /// to what has played (unlike [`Output::played_frames`]).
    pub fn frame_at_host_ns(&self, host_ns: u64) -> Option<u64> {
        self.shared.frame_at_host_ns(host_ns)
    }

    /// The rate the source is pulled at, Hz.
    pub fn sample_rate(&self) -> u32 {
        self.shared.rate
    }

    /// Interleaved channels the source fills.
    pub fn channels(&self) -> u16 {
        self.shared.channels
    }

    /// Whether this is the host-clock output with no device.
    pub fn is_null(&self) -> bool {
        matches!(self.backend, Backend::Null(_))
    }

    /// Stops the sound and freezes the clock. The ring is kept: resume
    /// plays on from it. Up to one device buffer (about 10 ms) already
    /// handed to the hardware is lost.
    pub fn pause(&self) {
        if self.shared.paused.load(Ordering::Acquire) {
            return;
        }
        self.shared.pause();
        if let Backend::Device(unit) = &self.backend {
            unit.stop();
        }
    }

    /// Plays on after [`Output::pause`].
    pub fn resume(&self) {
        if !self.shared.paused.load(Ordering::Acquire) {
            return;
        }
        self.shared.paused.store(false, Ordering::Release);
        if let Backend::Device(unit) = &self.backend {
            // A failed start leaves the clock frozen, which a host-clock
            // fallback in the caller can detect; nothing more to do here.
            let _ = unit.start();
        }
    }

    /// Drops everything queued. Move the source's read position first,
    /// then call this: a chunk the filler was computing from the old
    /// position is discarded too. The clock is not reset.
    pub fn flush(&self) {
        self.shared.flush();
    }

    /// How many times the system default output device changed while this
    /// output ran. The output follows the new device by itself.
    pub fn device_changes(&self) -> u64 {
        self.shared.device_changes.load(Ordering::Relaxed)
    }

    /// Device callbacks that found the ring short after playback began
    /// (a seek's flush counts once or twice; anything more is a source that
    /// cannot keep up).
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        match &mut self.backend {
            Backend::Device(unit) => unit.close(),
            Backend::Null(tick) => {
                if let Some(t) = tick.take() {
                    let _ = t.join();
                }
            }
        }
        if let Some(f) = self.filler.take() {
            let _ = f.join();
        }
    }
}

fn spawn_filler(
    shared: &Arc<Shared>,
    source: Source,
    chunk_frames: usize,
) -> Result<JoinHandle<()>, AudioError> {
    let s = shared.clone();
    std::thread::Builder::new()
        .name("showoff-audio-fill".into())
        .spawn(move || fill(s, source, chunk_frames))
        .map_err(|_| AudioError::InvalidConfig("cannot start the filler thread"))
}

/// The null output's "device": takes one chunk per chunk duration, on
/// deadlines from a fixed start so it does not drift.
fn null_device(shared: Arc<Shared>, chunk_frames: usize) {
    let mut buf = vec![0.0f32; chunk_frames * shared.channels as usize];
    let period_ns = chunk_frames as u64 * 1_000_000_000 / u64::from(shared.rate);
    let mut deadline = host_time_ns();
    while !shared.stop.load(Ordering::Acquire) {
        let now = host_time_ns();
        if now < deadline {
            std::thread::sleep(Duration::from_nanos((deadline - now).min(5_000_000)));
            continue;
        }
        shared.render(&mut buf, deadline);
        deadline += period_ns;
        if now > deadline + 20 * period_ns {
            // Asleep for a long time (machine suspended): do not catch up.
            deadline = now;
        }
    }
}

// ---- CoreAudio default output unit ---------------------------------------

struct DeviceUnit {
    unit: sys::AudioUnit,
    /// `Arc<Shared>` leaked into the render callback's refcon; reclaimed
    /// after the unit is disposed.
    refcon: *const Shared,
    watch: &'static DeviceWatch,
    closed: bool,
}

// SAFETY: an AudioUnit handle may be started, stopped and disposed from any
// thread; the refcon points at an `Arc<Shared>` whose contents are Sync.
unsafe impl Send for DeviceUnit {}

fn status(st: sys::OSStatus, what: &'static str) -> Result<(), AudioError> {
    if st == 0 {
        Ok(())
    } else {
        Err(AudioError::CoreAudio { what, status: st })
    }
}

impl DeviceUnit {
    fn open(shared: &Arc<Shared>, cfg: &OutputConfig) -> Result<Self, AudioError> {
        let desc = sys::AudioComponentDescription {
            componentType: sys::kAudioUnitType_Output,
            componentSubType: sys::kAudioUnitSubType_DefaultOutput,
            componentManufacturer: sys::kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        // SAFETY: `desc` is a valid description for the call.
        let comp = unsafe { sys::AudioComponentFindNext(ptr::null_mut(), &desc) };
        if comp.is_null() {
            return Err(AudioError::NoOutputDevice);
        }
        let mut unit: sys::AudioUnit = ptr::null_mut();
        // SAFETY: `comp` came from AudioComponentFindNext; `unit` is a
        // valid out pointer.
        status(
            unsafe { sys::AudioComponentInstanceNew(comp, &mut unit) },
            "open the default output unit",
        )?;
        let refcon = Arc::into_raw(shared.clone());
        let mut me = Self {
            unit,
            refcon,
            watch: DeviceWatch::install(Arc::downgrade(shared)),
            closed: false,
        };
        let ch = u32::from(cfg.channels);
        let asbd = sys::AudioStreamBasicDescription {
            mSampleRate: f64::from(cfg.sample_rate),
            mFormatID: sys::kAudioFormatLinearPCM,
            mFormatFlags: sys::kAudioFormatFlagIsFloat | sys::kAudioFormatFlagIsPacked,
            mBytesPerPacket: 4 * ch,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4 * ch,
            mChannelsPerFrame: ch,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        // SAFETY: `asbd` is a valid AudioStreamBasicDescription of the size
        // given; the unit is open.
        status(
            unsafe {
                sys::AudioUnitSetProperty(
                    me.unit,
                    sys::kAudioUnitProperty_StreamFormat,
                    sys::kAudioUnitScope_Input,
                    0,
                    (&asbd as *const sys::AudioStreamBasicDescription).cast(),
                    size_of::<sys::AudioStreamBasicDescription>() as u32,
                )
            },
            "set the output format",
        )
        .inspect_err(|_| me.close())?;
        let cb = sys::AURenderCallbackStruct {
            inputProc: render_callback,
            inputProcRefCon: refcon as *mut c_void,
        };
        // SAFETY: `cb` is a valid callback struct; its refcon stays valid
        // until `close` disposes the unit.
        status(
            unsafe {
                sys::AudioUnitSetProperty(
                    me.unit,
                    sys::kAudioUnitProperty_SetRenderCallback,
                    sys::kAudioUnitScope_Input,
                    0,
                    (&cb as *const sys::AURenderCallbackStruct).cast(),
                    size_of::<sys::AURenderCallbackStruct>() as u32,
                )
            },
            "set the render callback",
        )
        .inspect_err(|_| me.close())?;
        // SAFETY: the unit is open and configured.
        status(
            unsafe { sys::AudioUnitInitialize(me.unit) },
            "initialise the output unit",
        )
        .inspect_err(|_| me.close())?;
        Ok(me)
    }

    fn start(&self) -> Result<(), AudioError> {
        // SAFETY: the unit is open and initialised until `close`.
        status(
            unsafe { sys::AudioOutputUnitStart(self.unit) },
            "start the output",
        )
    }

    fn stop(&self) {
        // SAFETY: as in `start`. Synchronous: no callback runs after it
        // returns until the next start.
        let _ = unsafe { sys::AudioOutputUnitStop(self.unit) };
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.watch.remove();
        // SAFETY: the unit is open; after dispose no callback runs, so the
        // refcon's Arc can be reclaimed.
        unsafe {
            sys::AudioOutputUnitStop(self.unit);
            sys::AudioUnitUninitialize(self.unit);
            sys::AudioComponentInstanceDispose(self.unit);
            drop(Arc::from_raw(self.refcon));
        }
    }
}

impl Drop for DeviceUnit {
    fn drop(&mut self) {
        self.close();
    }
}

unsafe extern "C-unwind" fn render_callback(
    refcon: *mut c_void,
    flags: *mut u32,
    ts: *const sys::AudioTimeStamp,
    _bus: u32,
    frames: u32,
    io: *mut sys::AudioBufferList,
) -> sys::OSStatus {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if refcon.is_null() || io.is_null() {
            return;
        }
        // SAFETY: `refcon` is the `Arc<Shared>` leaked in `DeviceUnit::open`,
        // alive until the unit is disposed (after which no callback runs).
        let shared: &Shared = unsafe { &*(refcon as *const Shared) };
        // SAFETY: CoreAudio passes a valid buffer list for this call.
        let list = unsafe { &mut *io };
        if list.mNumberBuffers < 1 || list.mBuffers[0].mData.is_null() {
            return;
        }
        let b = &mut list.mBuffers[0];
        let len = (b.mDataByteSize as usize / size_of::<f32>())
            .min(frames as usize * shared.channels as usize);
        // SAFETY: the interleaved float buffer we asked for holds
        // `mDataByteSize` bytes at `mData`, f32-aligned.
        let out = unsafe { std::slice::from_raw_parts_mut(b.mData.cast::<f32>(), len) };
        // SAFETY: `ts` is null or valid for this call.
        let out_ns = match unsafe { ts.as_ref() } {
            Some(t) if t.mFlags & sys::kAudioTimeStampHostTimeValid != 0 => {
                host_ticks_to_ns(t.mHostTime)
            }
            _ => host_time_ns(),
        };
        shared.render(out, out_ns);
        if shared.paused.load(Ordering::Relaxed) && !flags.is_null() {
            // SAFETY: `flags` is valid for this call.
            unsafe { *flags |= sys::kAudioUnitRenderAction_OutputIsSilence };
        }
    }));
    0
}

/// A listener on the default output device: counts changes and refreshes
/// the latency. Leaked like `watch::Inner`, for the same reason.
struct DeviceWatch {
    active: AtomicBool,
    shared: Mutex<Option<Weak<Shared>>>,
}

fn default_output_addr() -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: sys::kAudioHardwarePropertyDefaultOutputDevice,
        mScope: sys::kAudioObjectPropertyScopeGlobal,
        mElement: sys::kAudioObjectPropertyElementMain,
    }
}

impl DeviceWatch {
    fn install(shared: Weak<Shared>) -> &'static Self {
        crate::watch::hal_own_thread();
        let w: &'static Self = Box::leak(Box::new(Self {
            active: AtomicBool::new(true),
            shared: Mutex::new(Some(shared)),
        }));
        let a = default_output_addr();
        // SAFETY: `device_listener` matches the proc signature; `w` lives
        // forever (leaked).
        let st = unsafe {
            sys::AudioObjectAddPropertyListener(
                sys::kAudioObjectSystemObject,
                &a,
                device_listener,
                w as *const Self as *mut c_void,
            )
        };
        if st != 0 {
            w.active.store(false, Ordering::Release);
        }
        w
    }

    fn remove(&'static self) {
        if !self.active.swap(false, Ordering::AcqRel) {
            *self.shared.lock() = None;
            return;
        }
        let a = default_output_addr();
        // SAFETY: removes the registration made in `install`.
        unsafe {
            sys::AudioObjectRemovePropertyListener(
                sys::kAudioObjectSystemObject,
                &a,
                device_listener,
                self as *const Self as *mut c_void,
            )
        };
        *self.shared.lock() = None;
    }
}

unsafe extern "C-unwind" fn device_listener(
    _obj: AudioObjectID,
    _n: u32,
    _addrs: *const AudioObjectPropertyAddress,
    data: *mut c_void,
) -> sys::OSStatus {
    if data.is_null() {
        return 0;
    }
    // SAFETY: `data` is the leaked `DeviceWatch`, never freed.
    let w: &DeviceWatch = unsafe { &*(data as *const DeviceWatch) };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !w.active.load(Ordering::Acquire) {
            return;
        }
        let Some(shared) = w.shared.lock().as_ref().and_then(Weak::upgrade) else {
            return;
        };
        shared.device_changes.fetch_add(1, Ordering::Relaxed);
        if let Some(id) = device::default_output_id() {
            shared
                .latency_ns
                .store(device::output_latency_ns(id), Ordering::Relaxed);
        }
    }));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_wraps() {
        let mut r = Ring::new(8);
        assert_eq!(r.push(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]), 6);
        let mut out = [0.0; 4];
        assert_eq!(r.pop(&mut out), 4);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(r.push(&[7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0]), 6);
        let mut out = [0.0; 10];
        assert_eq!(r.pop(&mut out), 8);
        assert_eq!(&out[..8], &[5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0]);
        r.push(&[1.0]);
        let g = r.generation;
        r.clear();
        assert_eq!((r.len, r.generation), (0, g + 1));
    }

    fn shared(rate: u32) -> Shared {
        Shared::new(&OutputConfig {
            sample_rate: rate,
            channels: 1,
            ahead_ms: 100,
            start_paused: false,
        })
    }

    #[test]
    fn clock_extrapolates_and_clamps() {
        let s = shared(1000); // 1 frame per ms
        s.ring.lock().push(&[0.5; 100]);
        let mut out = [0.0f32; 10];
        // Buffer of 10 frames heard from t = 1 s.
        s.render(&mut out, 1_000_000_000);
        assert_eq!(out, [0.5; 10]);
        assert_eq!(s.played_at(999_000_000), 0);
        assert_eq!(s.played_at(1_004_000_000), 4);
        assert_eq!(
            s.played_at(1_050_000_000),
            10,
            "clamped to what was handed over"
        );
        // Next buffer, heard 10 ms later.
        s.render(&mut out, 1_010_000_000);
        assert_eq!(s.played_at(1_015_000_000), 15);
        // Never backwards, even if asked about an earlier time.
        assert_eq!(s.played_at(1_001_000_000), 15);
    }

    #[test]
    fn host_time_mapping_both_ways() {
        let s = shared(1000);
        assert_eq!(s.host_ns_of_frame(0), None, "no callback yet");
        s.ring.lock().push(&[0.5; 100]);
        let mut out = [0.0f32; 10];
        s.latency_ns.store(5_000_000, Ordering::Relaxed);
        // Handed over at 1 s, heard 5 ms later.
        s.render(&mut out, 1_000_000_000);
        assert_eq!(s.host_ns_of_frame(0), Some(1_005_000_000));
        assert_eq!(s.host_ns_of_frame(40), Some(1_045_000_000));
        assert_eq!(s.frame_at_host_ns(1_045_000_000), Some(40));
        assert_eq!(s.frame_at_host_ns(1_000_000_000), Some(0));
        s.render(&mut out, 1_010_000_000);
        assert_eq!(s.host_ns_of_frame(10), Some(1_015_000_000));
        s.pause();
        assert_eq!(s.host_ns_of_frame(10), None, "paused");
    }

    #[test]
    fn underrun_silence_does_not_advance_the_clock() {
        let s = shared(1000);
        s.ring.lock().push(&[0.25; 4]);
        let mut out = [1.0f32; 10];
        s.render(&mut out, 0);
        assert_eq!(&out[..4], &[0.25; 4]);
        assert_eq!(&out[4..], &[0.0; 6]);
        assert_eq!(s.played_at(50_000_000), 4);
        s.render(&mut out, 10_000_000);
        assert_eq!(s.played_at(60_000_000), 4);
        // The first short buffer opens playback; only the second counts.
        assert_eq!(s.underruns.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn pause_freezes_and_flush_empties() {
        let s = shared(1000);
        s.ring.lock().push(&[0.1; 50]);
        let mut out = [0.0f32; 10];
        s.render(&mut out, host_time_ns());
        s.pause();
        let frozen = s.played_at(host_time_ns() + 1_000_000_000);
        // Paused: render writes silence and takes nothing.
        out.fill(1.0);
        s.render(&mut out, host_time_ns());
        assert_eq!(out, [0.0; 10]);
        assert_eq!(s.ring.lock().len, 40);
        assert_eq!(s.played_at(host_time_ns() + 5_000_000_000), frozen);
        s.flush();
        assert_eq!(s.ring.lock().len, 0);
    }

    /// The null output pulls the source in order at the sample rate and
    /// its clock follows the host clock. No sound.
    #[test]
    fn null_output_clock_and_seek() -> Result<(), AudioError> {
        let cursor = Arc::new(AtomicU64::new(0));
        let c = cursor.clone();
        let out = Output::null(
            OutputConfig {
                sample_rate: 48_000,
                channels: 2,
                ahead_ms: 100,
                start_paused: false,
            },
            move |buf: &mut [f32], ch| {
                for f in buf.chunks_mut(ch as usize) {
                    let n = c.fetch_add(1, Ordering::SeqCst);
                    f.fill(n as f32);
                }
            },
        )?;
        assert!(out.is_null());
        std::thread::sleep(Duration::from_millis(300));
        let p = out.played_frames();
        assert!(
            (9_600..=19_200).contains(&p),
            "played {p} frames in 300 ms at 48 kHz"
        );
        out.pause();
        let a = out.played_frames();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(out.played_frames(), a, "frozen while paused");
        // Seek: move the cursor, then flush.
        cursor.store(1_000_000, Ordering::SeqCst);
        out.flush();
        out.resume();
        std::thread::sleep(Duration::from_millis(100));
        assert!(out.played_frames() > a);
        Ok(())
    }

    /// The real default output device, if this machine has one: a 1 kHz
    /// tone at -46 dBFS for a quarter of a second.
    #[test]
    fn device_output_plays_a_quiet_tone() -> Result<(), AudioError> {
        let mut phase = 0.0f32;
        let out = match Output::start(move |buf: &mut [f32], ch| {
            for f in buf.chunks_mut(ch as usize) {
                let v = (phase * std::f32::consts::TAU).sin() * 0.005;
                phase = (phase + 1000.0 / 48_000.0).fract();
                f.fill(v);
            }
        }) {
            Ok(o) => o,
            Err(AudioError::NoOutputDevice) => return Ok(()),
            Err(e) => return Err(e),
        };
        std::thread::sleep(Duration::from_millis(250));
        let p = out.played_frames();
        out.pause();
        drop(out);
        // Generous: device start-up and latency eat part of the 250 ms.
        assert!(p > 1_000 && p < 14_400, "played {p} frames in 250 ms");
        Ok(())
    }
}
