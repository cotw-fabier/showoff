//! The microphone recorder for voiceover and narration (wave 20261201002821,
//! decisions 6 to 8): one input device through CoreAudio's AUHAL, written
//! as AAC 48 kHz mono by ExtAudioFile.
//!
//! Threads: the device's IO thread only renders the input into a
//! preallocated buffer and copies it, with its time stamp, into a bounded
//! queue (never blocks: if the queue is busy or full the buffer is dropped
//! and later filled with silence, so file time stays host time). A writer
//! thread drains the queue every few ms, fills gaps from the device's
//! sample times, mixes to mono, applies the pause gate, meters, and writes
//! the file.
//!
//! # Time
//!
//! Every input buffer carries CoreAudio's host time stamp of its first
//! sample. The sound reached the microphone [`MicRecorder::input_latency_ns`]
//! earlier (the device's latency, safety offset and stream latency). The
//! pause gate works on that "sound" time, so `pause_at(t)` / `resume_at(t)`
//! cut the take at the sample that reached the mic at `t`. Each stretch of
//! the file written without a break is a [`TakeSegment`]; the file has no
//! gaps, a pause simply leaves those samples out.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use parking_lot::Mutex;

use crate::file::{AacWriter, f32_format};
use crate::level::PeakMeter;
use crate::permission::{Permission, mic_permission};
use crate::sys::{self, AudioObjectID};
use crate::{AudioError, device, host_ticks_to_ns, host_time_ns};

/// Sample rate of every take file.
const FILE_RATE: u32 = 48_000;
/// Holes in the device's sample times up to this long are filled with
/// silence; longer ones start a new segment.
const MAX_FILL_S: f64 = 2.0;
/// How often `levels` is called, ns (about 15 a second).
const LEVEL_PERIOD_NS: u64 = 66_000_000;
/// No input callback for this long while running means the device is gone.
const STALL_NS: u64 = 2_000_000_000;

/// A stretch of the take written without a break: file frame
/// `file_frame` (at 48 kHz) carries CoreAudio's host time stamp `host_ns`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TakeSegment {
    /// First frame of the stretch in the file, 48 kHz.
    pub file_frame: u64,
    /// Host time stamp of that frame (mach absolute time in ns; the input
    /// latency is not subtracted).
    pub host_ns: u64,
}

/// Why a take ended by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TakeEnd {
    /// The input device was unplugged or stopped delivering. The file holds
    /// everything up to that moment and is already finished.
    DeviceLost,
}

/// A finished take.
#[derive(Clone, Debug, PartialEq)]
pub struct TakeInfo {
    /// The `.m4a` file (AAC 48 kHz mono).
    pub path: PathBuf,
    /// Its length, µs.
    pub duration_us: i64,
    /// Always 48000.
    pub sample_rate: u32,
    /// Its length in frames at `sample_rate`.
    pub frames: u64,
    /// Host time stamp of file frame 0 (`None` if nothing was written).
    pub first_sample_host_ns: Option<u64>,
    /// Subtract from a host time stamp to get when the sound reached the
    /// microphone, ns.
    pub input_latency_ns: u64,
    /// One entry per stretch written without a break (the first at frame
    /// 0; a new one after every resume).
    pub segments: Vec<TakeSegment>,
    /// Set when the take ended by itself.
    pub ended: Option<TakeEnd>,
}

impl TakeInfo {
    /// When the sound in file frame `file_frame` (48 kHz) reached the
    /// microphone, host ns. `None` past the end or for an empty take.
    pub fn sound_host_ns(&self, file_frame: u64) -> Option<u64> {
        if file_frame > self.frames {
            return None;
        }
        let i = self
            .segments
            .partition_point(|s| s.file_frame <= file_frame)
            .checked_sub(1)?;
        let s = self.segments[i];
        let dt = (file_frame - s.file_frame) as u128 * 1_000_000_000 / u128::from(FILE_RATE);
        Some((s.host_ns + dt as u64).saturating_sub(self.input_latency_ns))
    }
}

// ---- the pipeline: device buffers -> gap-filled, gated mono -> file -------

/// Where the mono samples go (the AAC file; a Vec in tests).
pub(crate) trait Sink: Send {
    fn write(&mut self, mono: &[f32]) -> Result<(), AudioError>;
}

impl Sink for AacWriter {
    fn write(&mut self, mono: &[f32]) -> Result<(), AudioError> {
        AacWriter::write(self, mono)
    }
}

/// A pause gate event: from sound time `at_ns` on, record (`on`) or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Gate {
    pub at_ns: u64,
    pub on: bool,
}

/// Whether sound at `t` is recorded under `gates` (sorted by time).
fn gate_on(gates: &[Gate], t: u64) -> bool {
    match gates.partition_point(|g| g.at_ns <= t) {
        0 => true,
        i => gates[i - 1].on,
    }
}

fn frames_to_ns(frames: u64, rate: f64) -> u64 {
    (frames as f64 * 1e9 / rate).round() as u64
}

type Levels = Box<dyn Fn(f32) + Send>;

pub(crate) struct Pipeline<S: Sink> {
    rate: f64,
    channels: usize,
    latency_ns: u64,
    sink: S,
    /// Device sample time expected next.
    next_st: Option<f64>,
    /// Device frames written to the file.
    dev_frames: u64,
    writing: bool,
    segments: Vec<TakeSegment>,
    mono: Vec<f32>,
    meter: PeakMeter,
    meter_since: Option<u64>,
    levels: Option<Levels>,
    error: Option<AudioError>,
}

impl<S: Sink> Pipeline<S> {
    pub(crate) fn new(
        rate: f64,
        channels: usize,
        latency_ns: u64,
        sink: S,
        levels: Option<Levels>,
    ) -> Self {
        Self {
            rate,
            channels: channels.max(1),
            latency_ns,
            sink,
            next_st: None,
            dev_frames: 0,
            writing: false,
            segments: Vec::new(),
            mono: Vec::new(),
            meter: PeakMeter::new(),
            meter_since: None,
            levels,
            error: None,
        }
    }

    fn file_frames(&self) -> u64 {
        (self.dev_frames as f64 * f64::from(FILE_RATE) / self.rate).round() as u64
    }

    /// One device buffer: interleaved `data` whose first frame has host
    /// time stamp `host_ns` and device sample time `sample_time`.
    pub(crate) fn push(
        &mut self,
        host_ns: u64,
        sample_time: Option<f64>,
        data: &[f32],
        gates: &[Gate],
    ) {
        let ch = self.channels;
        let frames = data.len() / ch;
        let mut skip = 0usize;
        if let (Some(exp), Some(st)) = (self.next_st, sample_time) {
            let d = st - exp;
            if d >= 0.5 {
                let gap = d.round() as u64;
                if gap as f64 <= self.rate * MAX_FILL_S {
                    let zeros = vec![0.0f32; gap as usize];
                    let at = host_ns.saturating_sub(frames_to_ns(gap, self.rate));
                    self.process(at, &zeros, gates);
                } else {
                    // Too long to fill: the next sample starts a segment.
                    self.writing = false;
                }
            } else if d <= -0.5 {
                skip = ((-d).round() as usize).min(frames);
            }
        }
        if let Some(st) = sample_time {
            self.next_st = Some(st + frames as f64);
        }
        let mut mono = std::mem::take(&mut self.mono);
        mono.clear();
        mono.extend(
            data[skip * ch..frames * ch]
                .chunks_exact(ch)
                .map(|f| f.iter().sum::<f32>() / ch as f32),
        );
        let at = host_ns + frames_to_ns(skip as u64, self.rate);
        self.process(at, &mono, gates);
        self.mono = mono;
    }

    /// Meters, gates and writes mono samples starting at host time `host0`.
    fn process(&mut self, host0: u64, mono: &[f32], gates: &[Gate]) {
        self.meter.push(mono);
        let since = *self.meter_since.get_or_insert(host0);
        if host0.saturating_sub(since) >= LEVEL_PERIOD_NS {
            if let (Some(db), Some(f)) = (self.meter.take_dbfs(), &self.levels) {
                f(db);
            }
            self.meter_since = Some(host0);
        }
        let (rate, lat) = (self.rate, self.latency_ns);
        let host_i = |i: usize| host0 + frames_to_ns(i as u64, rate);
        let on_at = |i: usize| gate_on(gates, host_i(i).saturating_sub(lat));
        let mut i = 0;
        while i < mono.len() {
            let on = on_at(i);
            let mut j = i + 1;
            while j < mono.len() && on_at(j) == on {
                j += 1;
            }
            if on {
                if !self.writing {
                    self.segments.push(TakeSegment {
                        file_frame: self.file_frames(),
                        host_ns: host_i(i),
                    });
                    self.writing = true;
                }
                if self.error.is_none()
                    && let Err(e) = self.sink.write(&mono[i..j])
                {
                    self.error = Some(e);
                }
                self.dev_frames += (j - i) as u64;
            } else {
                self.writing = false;
            }
            i = j;
        }
    }
}

// ---- shared between the device thread, the writer and the handle ---------

#[derive(Clone, Copy)]
struct Header {
    host_ns: u64,
    sample_time: Option<f64>,
    frames: usize,
}

struct Queue {
    headers: VecDeque<Header>,
    samples: VecDeque<f32>,
}

struct Shared {
    rate: f64,
    channels: usize,
    latency_ns: u64,
    queue: Mutex<Queue>,
    gates: Mutex<Vec<Gate>>,
    /// Host stamp of file frame 0, 0 = none yet.
    first_host: AtomicU64,
    dev_frames: AtomicU64,
    ended: AtomicBool,
    stop: AtomicBool,
    last_callback_ns: AtomicU64,
    dropped: AtomicU64,
    unit: AtomicPtr<c_void>,
}

impl Shared {
    /// The device thread's hand-off. Never waits for long.
    fn push_rt(&self, h: Header, data: &[f32]) {
        for _ in 0..256 {
            if let Some(mut q) = self.queue.try_lock() {
                let fits = q.headers.len() < q.headers.capacity()
                    && q.samples.capacity() - q.samples.len() >= data.len();
                if fits {
                    q.headers.push_back(h);
                    q.samples.extend(data.iter().copied());
                } else {
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                }
                return;
            }
            std::hint::spin_loop();
        }
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }

    fn drain(&self) -> (Vec<Header>, Vec<f32>) {
        let mut q = self.queue.lock();
        let h = q.headers.drain(..).collect();
        let s = q.samples.drain(..).collect();
        (h, s)
    }

    fn add_gate(&self, g: Gate) {
        let mut gates = self.gates.lock();
        let i = gates.partition_point(|x| x.at_ns <= g.at_ns);
        gates.insert(i, g);
    }

    fn stop_unit(&self) {
        let unit = self.unit.load(Ordering::Acquire);
        if !unit.is_null() {
            // SAFETY: the unit stays alive until `InputUnit::close`, which
            // clears this pointer first; stopping twice is harmless.
            unsafe { sys::AudioOutputUnitStop(unit) };
        }
    }
}

struct WriterDone {
    segments: Vec<TakeSegment>,
    dev_frames: u64,
    error: Option<AudioError>,
}

fn run_writer(
    shared: Arc<Shared>,
    mut pipe: Pipeline<AacWriter>,
    device: AudioObjectID,
) -> WriterDone {
    let started = host_time_ns();
    let mut last_check = started;
    loop {
        let stopping = shared.stop.load(Ordering::Acquire);
        let (headers, samples) = shared.drain();
        if !headers.is_empty() {
            let gates = shared.gates.lock().clone();
            let mut off = 0;
            for h in headers {
                let n = h.frames * shared.channels;
                let Some(data) = samples.get(off..off + n) else {
                    break;
                };
                off += n;
                pipe.push(h.host_ns, h.sample_time, data, &gates);
            }
            if let Some(s) = pipe.segments.first() {
                shared.first_host.store(s.host_ns.max(1), Ordering::Release);
            }
            shared.dev_frames.store(pipe.dev_frames, Ordering::Release);
        }
        if stopping {
            break;
        }
        let now = host_time_ns();
        if now.saturating_sub(last_check) >= 100_000_000 {
            last_check = now;
            let last = shared.last_callback_ns.load(Ordering::Acquire);
            // Before the first callback, allow twice as long (device start).
            let stalled = if last == 0 {
                now.saturating_sub(started) > 2 * STALL_NS
            } else {
                now.saturating_sub(last) > STALL_NS
            };
            if !device::is_alive(device) || stalled {
                shared.ended.store(true, Ordering::Release);
                shared.stop_unit();
                // One more pass for what arrived before the stop, then end.
                shared.stop.store(true, Ordering::Release);
                continue;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let Pipeline {
        sink,
        segments,
        dev_frames,
        error,
        ..
    } = pipe;
    let error = match (error, sink.finish()) {
        (Some(e), _) | (None, Err(e)) => Some(e),
        (None, Ok(())) => None,
    };
    WriterDone {
        segments,
        dev_frames,
        error,
    }
}

// ---- the AUHAL input unit ---------------------------------------------------

struct CallbackCtx {
    unit: AtomicPtr<c_void>,
    shared: Arc<Shared>,
    buf: Mutex<Vec<f32>>,
}

/// Owns the AUHAL instance and the callback context leaked into it.
struct InputUnit {
    unit: sys::AudioUnit,
    ctx: *const CallbackCtx,
}

// SAFETY: an AudioUnit may be stopped and disposed from any thread; the
// context is Sync (atomics, a mutex, an Arc of Sync data).
unsafe impl Send for InputUnit {}

fn status(st: sys::OSStatus, what: &'static str) -> Result<(), AudioError> {
    if st == 0 {
        Ok(())
    } else {
        Err(AudioError::CoreAudio { what, status: st })
    }
}

/// A raw AUHAL instance, disposed on drop unless taken.
struct RawUnit(sys::AudioUnit);

impl Drop for RawUnit {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: an instance we created and nobody else uses.
            unsafe {
                sys::AudioOutputUnitStop(self.0);
                sys::AudioUnitUninitialize(self.0);
                sys::AudioComponentInstanceDispose(self.0);
            }
        }
    }
}

fn set_prop<T>(
    unit: sys::AudioUnit,
    id: u32,
    scope: u32,
    el: u32,
    v: &T,
    what: &'static str,
) -> Result<(), AudioError> {
    // SAFETY: `v` is a valid value of the property's type and size.
    status(
        unsafe {
            sys::AudioUnitSetProperty(
                unit,
                id,
                scope,
                el,
                (v as *const T).cast(),
                size_of::<T>() as u32,
            )
        },
        what,
    )
}

/// Creates an AUHAL on `device` with input on and output off; returns it
/// with the device's input rate and channel count.
fn open_auhal(device: AudioObjectID) -> Result<(RawUnit, f64, u32), AudioError> {
    let desc = sys::AudioComponentDescription {
        componentType: sys::kAudioUnitType_Output,
        componentSubType: sys::kAudioUnitSubType_HALOutput,
        componentManufacturer: sys::kAudioUnitManufacturer_Apple,
        componentFlags: 0,
        componentFlagsMask: 0,
    };
    // SAFETY: valid description.
    let comp = unsafe { sys::AudioComponentFindNext(ptr::null_mut(), &desc) };
    if comp.is_null() {
        return Err(AudioError::NoInputDevice);
    }
    let mut unit: sys::AudioUnit = ptr::null_mut();
    // SAFETY: `comp` is a component; `unit` a valid out pointer.
    status(
        unsafe { sys::AudioComponentInstanceNew(comp, &mut unit) },
        "open the input unit",
    )?;
    let raw = RawUnit(unit);
    let on: u32 = 1;
    let off: u32 = 0;
    set_prop(
        unit,
        sys::kAudioOutputUnitProperty_EnableIO,
        sys::kAudioUnitScope_Input,
        1,
        &on,
        "enable input",
    )?;
    set_prop(
        unit,
        sys::kAudioOutputUnitProperty_EnableIO,
        sys::kAudioUnitScope_Output,
        0,
        &off,
        "disable output",
    )?;
    set_prop(
        unit,
        sys::kAudioOutputUnitProperty_CurrentDevice,
        sys::kAudioUnitScope_Global,
        0,
        &device,
        "select the input device",
    )?;
    let mut hw = sys::AudioStreamBasicDescription::default();
    let mut size = size_of::<sys::AudioStreamBasicDescription>() as u32;
    // SAFETY: `hw` is a writable ASBD of `size` bytes.
    status(
        unsafe {
            sys::AudioUnitGetProperty(
                unit,
                sys::kAudioUnitProperty_StreamFormat,
                sys::kAudioUnitScope_Input,
                1,
                (&mut hw as *mut sys::AudioStreamBasicDescription).cast(),
                &mut size,
            )
        },
        "read the input format",
    )?;
    if hw.mSampleRate <= 0.0 || hw.mChannelsPerFrame == 0 {
        return Err(AudioError::UnsupportedFormat(
            "input device reports no format",
        ));
    }
    let ch = hw.mChannelsPerFrame.min(64);
    // The client side: interleaved f32 at the device's own rate (AUHAL does
    // not convert input rates; ExtAudioFile does, to 48 kHz).
    let client = f32_format(hw.mSampleRate, ch);
    set_prop(
        unit,
        sys::kAudioUnitProperty_StreamFormat,
        sys::kAudioUnitScope_Output,
        1,
        &client,
        "set the input client format",
    )?;
    Ok((raw, hw.mSampleRate, ch))
}

impl InputUnit {
    fn start(mut raw: RawUnit, shared: &Arc<Shared>) -> Result<Self, AudioError> {
        let unit = raw.0;
        let ctx = Box::into_raw(Box::new(CallbackCtx {
            unit: AtomicPtr::new(ptr::null_mut()),
            shared: shared.clone(),
            buf: Mutex::new(vec![0.0; 16_384 * shared.channels]),
        }));
        raw.0 = ptr::null_mut();
        let me = Self { unit, ctx };
        let cb = sys::AURenderCallbackStruct {
            inputProc: input_callback,
            inputProcRefCon: ctx.cast(),
        };
        set_prop(
            unit,
            sys::kAudioOutputUnitProperty_SetInputCallback,
            sys::kAudioUnitScope_Global,
            0,
            &cb,
            "set the input callback",
        )?;
        // SAFETY: configured unit.
        status(
            unsafe { sys::AudioUnitInitialize(unit) },
            "initialise the input unit",
        )?;
        // SAFETY: `ctx` is alive until `close`.
        unsafe { &*ctx }.unit.store(unit, Ordering::Release);
        shared.unit.store(unit, Ordering::Release);
        // SAFETY: initialised unit.
        status(
            unsafe { sys::AudioOutputUnitStart(unit) },
            "start the input",
        )?;
        Ok(me)
    }
}

impl Drop for InputUnit {
    fn drop(&mut self) {
        // SAFETY: `ctx` is the box leaked in `start`, alive until here.
        let ctx = unsafe { &*self.ctx };
        ctx.shared.unit.store(ptr::null_mut(), Ordering::Release);
        // SAFETY: our unit; after dispose no callback runs, so the context
        // can be reclaimed.
        unsafe {
            sys::AudioOutputUnitStop(self.unit);
            sys::AudioUnitUninitialize(self.unit);
            sys::AudioComponentInstanceDispose(self.unit);
            drop(Box::from_raw(self.ctx as *mut CallbackCtx));
        }
    }
}

unsafe extern "C-unwind" fn input_callback(
    refcon: *mut c_void,
    flags: *mut u32,
    ts: *const sys::AudioTimeStamp,
    _bus: u32,
    frames: u32,
    _io: *mut sys::AudioBufferList,
) -> sys::OSStatus {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if refcon.is_null() || ts.is_null() {
            return;
        }
        // SAFETY: `refcon` is the `CallbackCtx` leaked in `InputUnit::start`,
        // alive until the unit is disposed.
        let ctx = unsafe { &*(refcon as *const CallbackCtx) };
        let unit = ctx.unit.load(Ordering::Acquire);
        if unit.is_null() {
            return;
        }
        let Some(mut buf) = ctx.buf.try_lock() else {
            return;
        };
        let ch = ctx.shared.channels;
        let n = frames as usize * ch;
        if n > buf.len() {
            ctx.shared.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut list = sys::AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [sys::AudioBuffer {
                mNumberChannels: ch as u32,
                mDataByteSize: (n * 4) as u32,
                mData: buf.as_mut_ptr().cast(),
            }],
        };
        // SAFETY: `list` points at `n` writable f32 in the client format;
        // `ts` and `flags` are CoreAudio's for this cycle.
        let st = unsafe { sys::AudioUnitRender(unit, flags, ts, 1, frames, &mut list) };
        if st != 0 {
            return;
        }
        // SAFETY: checked non-null above; valid for this call.
        let t = unsafe { &*ts };
        let now = host_time_ns();
        let host_ns = if t.mFlags & sys::kAudioTimeStampHostTimeValid != 0 {
            host_ticks_to_ns(t.mHostTime)
        } else {
            now
        };
        let sample_time =
            (t.mFlags & sys::kAudioTimeStampSampleTimeValid != 0).then_some(t.mSampleTime);
        ctx.shared.last_callback_ns.store(now, Ordering::Release);
        ctx.shared.push_rt(
            Header {
                host_ns,
                sample_time,
                frames: frames as usize,
            },
            &buf[..n],
        );
    }));
    0
}

// ---- the handle ---------------------------------------------------------------

/// Records the microphone to an AAC 48 kHz mono `.m4a` file.
///
/// Dropping it without [`MicRecorder::stop`] or [`MicRecorder::cancel`]
/// stops it and keeps the finished file.
pub struct MicRecorder {
    shared: Arc<Shared>,
    unit: Option<InputUnit>,
    writer: Option<JoinHandle<WriterDone>>,
    path: PathBuf,
    uid: String,
}

impl std::fmt::Debug for MicRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MicRecorder")
            .field("device", &self.uid)
            .field("path", &self.path)
            .field("recorded_us", &self.recorded_us())
            .finish()
    }
}

impl MicRecorder {
    /// Starts recording input device `device` (a CoreAudio UID, as
    /// [`crate::AudioDevice::id`]) or the system default input at this
    /// moment, into `path` (created or replaced). `levels(peak_dbfs)` is
    /// called about 15 times a second on the writer thread, also while
    /// paused. Never shows a permission prompt itself when access was
    /// denied; ask with [`crate::request_mic_permission`] first.
    pub fn start(
        device: Option<&str>,
        path: &Path,
        levels: impl Fn(f32) + Send + 'static,
    ) -> Result<Self, AudioError> {
        Self::open(device, path, Box::new(levels), false)
    }

    /// [`MicRecorder::start`], but paused from the first sample: the device
    /// runs (and levels come) while nothing is written until a resume. The
    /// voiceover's form: start with the pre-roll, then
    /// [`MicRecorder::resume_at`] the moment the take begins.
    pub fn start_paused(
        device: Option<&str>,
        path: &Path,
        levels: impl Fn(f32) + Send + 'static,
    ) -> Result<Self, AudioError> {
        Self::open(device, path, Box::new(levels), true)
    }

    fn open(
        device: Option<&str>,
        path: &Path,
        levels: Levels,
        paused: bool,
    ) -> Result<Self, AudioError> {
        if mic_permission() == Permission::Denied {
            return Err(AudioError::PermissionDenied);
        }
        let (dev, uid) = device::resolve_input(device)?;
        let (raw, rate, ch) = open_auhal(dev)?;
        let latency_ns = device::input_latency_ns(dev);
        let writer = AacWriter::create(path, rate)?;
        let cleanup = |e: AudioError| {
            let _ = std::fs::remove_file(path);
            e
        };
        let ch = ch as usize;
        let shared = Arc::new(Shared {
            rate,
            channels: ch,
            latency_ns,
            queue: Mutex::new(Queue {
                headers: VecDeque::with_capacity(1024),
                samples: VecDeque::with_capacity((rate as usize * 2).max(48_000) * ch),
            }),
            gates: Mutex::new(if paused {
                vec![Gate {
                    at_ns: 0,
                    on: false,
                }]
            } else {
                Vec::new()
            }),
            first_host: AtomicU64::new(0),
            dev_frames: AtomicU64::new(0),
            ended: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            last_callback_ns: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            unit: AtomicPtr::new(ptr::null_mut()),
        });
        let pipe = Pipeline::new(rate, ch, latency_ns, writer, Some(levels));
        let s = shared.clone();
        let handle = std::thread::Builder::new()
            .name("showoff-mic-writer".into())
            .spawn(move || run_writer(s, pipe, dev))
            .map_err(|_| cleanup(AudioError::File("cannot start the writer thread".into())))?;
        let unit = match InputUnit::start(raw, &shared) {
            Ok(u) => u,
            Err(e) => {
                shared.stop.store(true, Ordering::Release);
                let _ = handle.join();
                return Err(cleanup(e));
            }
        };
        Ok(Self {
            shared,
            unit: Some(unit),
            writer: Some(handle),
            path: path.to_owned(),
            uid,
        })
    }

    /// The UID of the device being recorded.
    pub fn device_uid(&self) -> &str {
        &self.uid
    }

    /// CoreAudio's host time stamp of file sample 0; `None` until it has
    /// been written. The sound reached the mic
    /// [`MicRecorder::input_latency_ns`] earlier.
    pub fn first_sample_host_ns(&self) -> Option<u64> {
        match self.shared.first_host.load(Ordering::Acquire) {
            0 => None,
            v => Some(v),
        }
    }

    /// From the microphone to the host time stamp, ns (device latency,
    /// safety offset and stream latency).
    pub fn input_latency_ns(&self) -> u64 {
        self.shared.latency_ns
    }

    /// Length of the file so far, µs.
    pub fn recorded_us(&self) -> i64 {
        (self.shared.dev_frames.load(Ordering::Acquire) as f64 * 1e6 / self.shared.rate) as i64
    }

    /// Stops adding to the file from now on (sound that reached the mic
    /// before this call is kept). Levels keep coming.
    pub fn pause(&self) {
        self.pause_at(host_time_ns());
    }

    /// Records again from now on, with no gap in the file.
    pub fn resume(&self) {
        self.resume_at(host_time_ns());
    }

    /// Leaves out sound that reaches the mic at or after `sound_host_ns`
    /// (host ns, latency already accounted for), until a resume.
    pub fn pause_at(&self, sound_host_ns: u64) {
        self.shared.add_gate(Gate {
            at_ns: sound_host_ns,
            on: false,
        });
    }

    /// Records sound that reaches the mic at or after `sound_host_ns`.
    /// Exact to one device sample, so with `pause()` right after start and
    /// `resume_at(t)` file sample 0 is the sound at `t`.
    pub fn resume_at(&self, sound_host_ns: u64) {
        self.shared.add_gate(Gate {
            at_ns: sound_host_ns,
            on: true,
        });
    }

    /// Whether sound arriving now is left out.
    pub fn is_paused(&self) -> bool {
        !gate_on(&self.shared.gates.lock(), host_time_ns())
    }

    /// `Some` once the take ended by itself (device lost). The file is
    /// finished; [`MicRecorder::stop`] still returns it.
    pub fn ended(&self) -> Option<TakeEnd> {
        self.shared
            .ended
            .load(Ordering::Acquire)
            .then_some(TakeEnd::DeviceLost)
    }

    /// Device buffers that could not be queued (filled with silence).
    pub fn dropped_buffers(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }

    fn finish(&mut self) -> Option<WriterDone> {
        // Stop the device first (synchronous: no callback after it), then
        // let the writer drain and close the file.
        drop(self.unit.take());
        self.shared.stop.store(true, Ordering::Release);
        self.writer.take().and_then(|h| h.join().ok())
    }

    /// Stops and finishes the file.
    pub fn stop(mut self) -> Result<TakeInfo, AudioError> {
        let done = self
            .finish()
            .ok_or(AudioError::File("the writer thread panicked".into()))?;
        if let Some(e) = done.error {
            return Err(e);
        }
        let frames =
            (done.dev_frames as f64 * f64::from(FILE_RATE) / self.shared.rate).round() as u64;
        Ok(TakeInfo {
            path: self.path.clone(),
            duration_us: (frames as u128 * 1_000_000 / u128::from(FILE_RATE)) as i64,
            sample_rate: FILE_RATE,
            frames,
            first_sample_host_ns: done.segments.first().map(|s| s.host_ns),
            input_latency_ns: self.shared.latency_ns,
            segments: done.segments,
            ended: self.ended(),
        })
    }

    /// Stops and deletes the file.
    pub fn cancel(mut self) {
        self.finish();
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for MicRecorder {
    fn drop(&mut self) {
        if self.writer.is_some() {
            self.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct VecSink(Vec<f32>);
    impl Sink for VecSink {
        fn write(&mut self, mono: &[f32]) -> Result<(), AudioError> {
            self.0.extend_from_slice(mono);
            Ok(())
        }
    }

    fn pipe(rate: f64, ch: usize, lat: u64) -> Pipeline<VecSink> {
        Pipeline::new(rate, ch, lat, VecSink(Vec::new()), None)
    }

    /// Feeds `secs` of a ramp (value = device frame index) in 480-frame
    /// buffers starting at host 1 s.
    fn feed(p: &mut Pipeline<VecSink>, frames: usize, gates: &[Gate], skip_buffer: Option<usize>) {
        let rate = p.rate;
        let ch = p.channels;
        for (k, start) in (0..frames).step_by(480).enumerate() {
            if Some(k) == skip_buffer {
                continue;
            }
            let data: Vec<f32> = (start..start + 480)
                .flat_map(|i| std::iter::repeat_n(i as f32, ch))
                .collect();
            let host = 1_000_000_000 + frames_to_ns(start as u64, rate);
            p.push(host, Some(start as f64), &data, gates);
        }
    }

    #[test]
    fn continuous_take_is_one_segment() {
        let mut p = pipe(48_000.0, 2, 0);
        feed(&mut p, 48_000, &[], None);
        assert_eq!(p.sink.0.len(), 48_000);
        assert_eq!(p.sink.0[1234], 1234.0, "stereo mixed to mono, in order");
        assert_eq!(
            p.segments,
            vec![TakeSegment {
                file_frame: 0,
                host_ns: 1_000_000_000
            }]
        );
    }

    #[test]
    fn dropped_buffer_becomes_silence_and_keeps_time() {
        let mut p = pipe(48_000.0, 1, 0);
        feed(&mut p, 48_000, &[], Some(10));
        assert_eq!(p.sink.0.len(), 48_000);
        assert!(p.sink.0[4800..5280].iter().all(|&v| v == 0.0));
        assert_eq!(p.sink.0[5280], 5280.0);
        assert_eq!(p.segments.len(), 1);
    }

    #[test]
    fn pause_leaves_no_gap_and_gates_by_sound_time() {
        // 10 ms latency: the gate times are sound times, host stamps are
        // 10 ms later.
        let lat = 10_000_000;
        let mut p = pipe(48_000.0, 1, lat);
        // Sound at host 1.1 s .. 1.3 s is left out. In host-stamp terms
        // that is 1.11 s .. 1.31 s, i.e. device frames 5280 .. 14880.
        let gates = [
            Gate {
                at_ns: 1_100_000_000,
                on: false,
            },
            Gate {
                at_ns: 1_300_000_000,
                on: true,
            },
        ];
        feed(&mut p, 48_000, &gates, None);
        assert_eq!(p.sink.0.len(), 48_000 - 9_600);
        assert_eq!(p.sink.0[5279], 5279.0);
        assert_eq!(
            p.sink.0[5280], 14_880.0,
            "no gap: resumes on the next frame"
        );
        assert_eq!(p.segments.len(), 2);
        assert_eq!(p.segments[1].file_frame, 5280);
        assert_eq!(p.segments[1].host_ns, 1_310_000_000);
        let info = TakeInfo {
            path: PathBuf::new(),
            duration_us: 0,
            sample_rate: FILE_RATE,
            frames: p.sink.0.len() as u64,
            first_sample_host_ns: Some(p.segments[0].host_ns),
            input_latency_ns: lat,
            segments: p.segments.clone(),
            ended: None,
        };
        assert_eq!(info.sound_host_ns(0), Some(990_000_000));
        assert_eq!(info.sound_host_ns(5280), Some(1_300_000_000));
        assert_eq!(info.sound_host_ns(5280 + 48), Some(1_301_000_000));
    }

    #[test]
    fn start_paused_then_resume_at_starts_on_that_sample() {
        let mut p = pipe(48_000.0, 1, 0);
        let gates = [
            Gate {
                at_ns: 0,
                on: false,
            },
            Gate {
                at_ns: 1_250_000_000,
                on: true,
            },
        ];
        feed(&mut p, 48_000, &gates, None);
        assert_eq!(p.sink.0[0], 12_000.0);
        assert_eq!(p.segments[0].host_ns, 1_250_000_000);
    }

    #[test]
    fn device_rate_maps_to_file_frames() {
        let mut p = pipe(16_000.0, 2, 0);
        let gates = [
            Gate {
                at_ns: 1_500_000_000,
                on: false,
            },
            Gate {
                at_ns: 1_600_000_000,
                on: true,
            },
        ];
        feed(&mut p, 32_000, &gates, None);
        // 0.5 s written before the pause = 24000 file frames at 48 kHz.
        assert_eq!(p.segments[1].file_frame, 24_000);
    }

    #[test]
    fn overlap_is_trimmed() {
        let mut p = pipe(48_000.0, 1, 0);
        p.push(1_000_000_000, Some(0.0), &[1.0; 480], &[]);
        // Next buffer claims to start 80 frames early.
        p.push(1_008_333_333, Some(400.0), &[2.0; 480], &[]);
        assert_eq!(p.sink.0.len(), 880);
        assert_eq!(p.sink.0[479], 1.0);
        assert_eq!(p.sink.0[480], 2.0);
    }

    #[test]
    fn levels_are_reported() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        let mut p = Pipeline::new(
            48_000.0,
            1,
            0,
            VecSink(Vec::new()),
            Some(Box::new(move |db| g.lock().push(db))),
        );
        for k in 0..100u64 {
            p.push(
                1_000_000_000 + k * 10_000_000,
                Some(k as f64 * 480.0),
                &[0.1; 480],
                &[],
            );
        }
        let got = got.lock();
        assert!(
            (13..=16).contains(&got.len()),
            "{} level readings in 1 s",
            got.len()
        );
        assert!(got.iter().all(|db| (*db - -20.0).abs() < 0.1));
    }
    // ---- the real device (skipped without a default input or a grant) ----
    // Recordings go to temp dirs, are a fraction of a second long, are only
    // measured (length, timing, levels), never played, and are deleted.

    fn mic_ready() -> bool {
        mic_permission() == Permission::Granted && crate::default_input_device().is_some()
    }

    #[test]
    fn records_pauses_and_stops_on_the_default_device() {
        if !mic_ready() {
            eprintln!("skipped: no default input or no microphone grant");
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("take.m4a");
        let levels = Arc::new(AtomicU64::new(0));
        let l = levels.clone();
        let t0 = host_time_ns();
        let rec = MicRecorder::start(None, &path, move |_| {
            l.fetch_add(1, Ordering::Relaxed);
        })
        .expect("start");
        std::thread::sleep(Duration::from_millis(400));
        rec.pause();
        assert!(rec.is_paused());
        let paused_at = rec.recorded_us();
        std::thread::sleep(Duration::from_millis(300));
        rec.resume();
        std::thread::sleep(Duration::from_millis(300));
        let first = rec.first_sample_host_ns().expect("first sample");
        let info = rec.stop().expect("stop");
        println!(
            "start->first stamp {:.1} ms, input latency {:.2} ms, recorded {} us (paused at {} us), segments {:?}",
            (first as f64 - t0 as f64) / 1e6,
            info.input_latency_ns as f64 / 1e6,
            info.duration_us,
            paused_at,
            info.segments
        );
        assert_eq!(info.sample_rate, 48_000);
        assert_eq!(
            info.segments.len(),
            2,
            "one stretch before and one after the pause"
        );
        assert_eq!(info.first_sample_host_ns, Some(first));
        // ~0.7 s of the 1.0 s run went into the file (minus device start).
        assert!(
            (450_000..=800_000).contains(&info.duration_us),
            "{} us",
            info.duration_us
        );
        // The paused 300 ms are left out: the second segment's host stamp
        // is about 300 ms past where the first one's file time would put it.
        let s1 = info.segments[1];
        let continuous = info.segments[0].host_ns + s1.file_frame * 1_000_000_000 / 48_000;
        let skipped_ms = (s1.host_ns - continuous) as f64 / 1e6;
        assert!(
            (250.0..=380.0).contains(&skipped_ms),
            "skipped {skipped_ms} ms"
        );
        assert!(
            levels.load(Ordering::Relaxed) >= 8,
            "levels while recording and paused"
        );
        let decoded = crate::decode_mono_48k(&path).expect("decode");
        assert!(
            (decoded.len() as i64 - info.frames as i64).abs() <= 2,
            "file {} frames, reported {}",
            decoded.len(),
            info.frames
        );
        assert!(info.ended.is_none());
    }

    /// Prints the latency terms of the default devices (for the notes).
    #[test]
    fn latency_parts_of_default_devices() {
        for (name, scope, id) in [
            (
                "input",
                sys::kAudioObjectPropertyScopeInput,
                crate::default_input_device()
                    .and_then(|u| device::resolve_input(Some(&u)).ok())
                    .map(|d| d.0),
            ),
            (
                "output",
                sys::kAudioObjectPropertyScopeOutput,
                device::default_output_id(),
            ),
        ] {
            if let Some(id) = id {
                let (p, rate) = device::latency_parts(id, scope);
                println!(
                    "{name}: device {} + safety {} + stream {} frames at {rate} Hz",
                    p[0], p[1], p[2]
                );
            }
        }
    }

    #[test]
    fn cancel_deletes_and_bad_uid_fails() {
        if !mic_ready() {
            eprintln!("skipped: no default input or no microphone grant");
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("take.m4a");
        match MicRecorder::start(Some("showoff-no-such-device"), &path, |_| {}) {
            Err(AudioError::DeviceNotFound(uid)) => assert_eq!(uid, "showoff-no-such-device"),
            other => panic!("expected DeviceNotFound, got {other:?}"),
        }
        assert!(!path.exists());
        let rec = MicRecorder::start(None, &path, |_| {}).expect("start");
        std::thread::sleep(Duration::from_millis(150));
        assert!(path.exists());
        rec.cancel();
        assert!(!path.exists(), "cancel deletes the file");
    }

    /// Device loss mid-take: record from a private aggregate device over
    /// the default input (visible to this process only, no system setting
    /// touched), destroy it after 0.5 s; the take must end by itself with
    /// what was recorded, in a finished, decodable file.
    #[test]
    fn device_loss_ends_the_take_cleanly() {
        if !mic_ready() {
            eprintln!("skipped: no default input or no microphone grant");
            return;
        }
        let Some(under) = crate::default_input_device() else {
            return;
        };
        let agg = aggregate::create(&under, "showoff.audio.loss-test").expect("aggregate");
        // The HAL publishes a new device asynchronously.
        let mut ok = false;
        for _ in 0..50 {
            if device::resolve_input(Some("showoff.audio.loss-test")).is_ok() {
                ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ok, "aggregate device did not appear");
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("take.m4a");
        let rec = MicRecorder::start(Some("showoff.audio.loss-test"), &path, |_| {});
        let rec = match rec {
            Ok(r) => r,
            Err(e) => {
                aggregate::destroy(agg);
                panic!("start on the aggregate: {e}");
            }
        };
        std::thread::sleep(Duration::from_millis(500));
        let before = rec.recorded_us();
        let lost_at = std::time::Instant::now();
        aggregate::destroy(agg);
        while rec.ended().is_none() && lost_at.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let noticed = lost_at.elapsed();
        assert_eq!(rec.ended(), Some(TakeEnd::DeviceLost), "not noticed in 5 s");
        let info = rec.stop().expect("stop after loss");
        println!(
            "loss noticed after {:.0} ms; recorded {} us before, {} us in the file",
            noticed.as_secs_f64() * 1e3,
            before,
            info.duration_us
        );
        assert_eq!(info.ended, Some(TakeEnd::DeviceLost));
        assert!(info.duration_us >= before && info.duration_us < 1_000_000);
        let decoded = crate::decode_mono_48k(&path).expect("finished file decodes");
        assert!((decoded.len() as i64 - info.frames as i64).abs() <= 2);
    }

    mod aggregate {
        //! A private aggregate input device (toll-free bridged NSDictionary),
        //! as in the M2 `watch --probe` example.
        use objc2::rc::autoreleasepool;
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use std::ffi::{CString, c_void};

        #[link(name = "CoreAudio", kind = "framework")]
        unsafe extern "C" {
            fn AudioHardwareCreateAggregateDevice(desc: *const c_void, out: *mut u32) -> i32;
            fn AudioHardwareDestroyAggregateDevice(id: u32) -> i32;
        }

        fn ns(s: &str) -> *mut AnyObject {
            let c = CString::new(s).expect("no NUL");
            // SAFETY: NUL-terminated UTF-8; returns an autoreleased NSString
            // kept by the enclosing pool.
            unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
        }

        fn dict(pairs: &[(*mut AnyObject, *mut AnyObject)]) -> *mut AnyObject {
            let keys: Vec<_> = pairs.iter().map(|p| p.0).collect();
            let vals: Vec<_> = pairs.iter().map(|p| p.1).collect();
            // SAFETY: both arrays hold `count` valid objects.
            unsafe {
                msg_send![class!(NSDictionary), dictionaryWithObjects: vals.as_ptr(), forKeys: keys.as_ptr(), count: pairs.len()]
            }
        }

        pub fn create(sub_uid: &str, uid: &str) -> Result<u32, i32> {
            autoreleasepool(|_| {
                let sub = dict(&[(ns("uid"), ns(sub_uid))]);
                let v = [sub];
                // SAFETY: one valid object.
                let subs: *mut AnyObject = unsafe {
                    msg_send![class!(NSArray), arrayWithObjects: v.as_ptr(), count: 1usize]
                };
                // SAFETY: returns an autoreleased NSNumber.
                let one: *mut AnyObject =
                    unsafe { msg_send![class!(NSNumber), numberWithInt: 1i32] };
                let desc = dict(&[
                    (ns("uid"), ns(uid)),
                    (ns("name"), ns("ShowOff loss test")),
                    (ns("private"), one),
                    (ns("subdevices"), subs),
                    (ns("master"), ns(sub_uid)),
                ]);
                let mut id = 0u32;
                // SAFETY: an NSDictionary is a CFDictionaryRef; valid out ptr.
                let st =
                    unsafe { AudioHardwareCreateAggregateDevice(desc as *const c_void, &mut id) };
                if st == 0 { Ok(id) } else { Err(st) }
            })
        }

        pub fn destroy(id: u32) {
            // SAFETY: destroys the aggregate this process created.
            unsafe { AudioHardwareDestroyAggregateDevice(id) };
        }
    }
}
