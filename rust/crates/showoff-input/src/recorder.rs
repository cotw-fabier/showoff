//! The input recorder: a listen-only event tap on its own thread and run
//! loop, a poll thread for the cursor image (and the position when there is
//! no tap), both writing SOIT records through one buffered writer that is
//! flushed once a second.

use std::collections::HashSet;
use std::ffi::c_void;
use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::cursor;
use crate::error::InputError;
use crate::format::{CaptureFrame, Event, Header, Mark, Record, Writer};
use crate::permission::{Permission, permission_status};
use crate::sys::{self, CGEventRef};

/// How often buffered records are handed to the file. A crash loses at most
/// this much input.
pub const FLUSH_INTERVAL: Duration = Duration::from_secs(1);
/// Cursor image poll rate.
pub const CURSOR_POLL_HZ: u32 = 30;
/// Position poll rate when there is no event tap.
pub const POSITION_POLL_HZ: u32 = 60;

/// What to record besides the cursor (position and image are always
/// recorded and need no permission).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputOptions {
    /// Mouse buttons and scrolling. Needs Input Monitoring; without it the
    /// recording goes on with the cursor only.
    pub clicks: bool,
    /// Key down / up and modifier changes, for keystroke display. When
    /// false no key or modifier record is ever written, and the event tap
    /// does not even subscribe to key events.
    pub keys: bool,
}

impl Default for InputOptions {
    /// Clicks on, keys off: the settings' defaults.
    fn default() -> Self {
        Self {
            clicks: true,
            keys: false,
        }
    }
}

/// What a finished recording holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputSummary {
    /// The track file.
    pub path: PathBuf,
    /// Records written.
    pub records: u64,
    /// File size, header included.
    pub bytes: u64,
    /// Move records (from the tap or from polling).
    pub moves: u64,
    /// Button records.
    pub buttons: u64,
    /// Scroll records.
    pub scrolls: u64,
    /// Key and modifier records (zero unless keys were on).
    pub keys: u64,
    /// Distinct cursor images stored.
    pub cursor_images: u64,
    /// Times the cursor image changed (including the first).
    pub cursor_changes: u64,
    /// Whether the event tap ran. False without Input Monitoring: then the
    /// position was polled and there are no clicks, scrolls or keys.
    pub tap: bool,
    /// Times the system disabled the tap (it is re-enabled at once after a
    /// timeout).
    pub tap_disabled: u64,
    /// The first write error, if any. Records after it may be missing; what
    /// reached the file still reads.
    pub write_error: Option<String>,
    /// From start to stop.
    pub duration: Duration,
}

#[derive(Default)]
struct Counts {
    moves: AtomicU64,
    buttons: AtomicU64,
    scrolls: AtomicU64,
    keys: AtomicU64,
    cursor_images: AtomicU64,
    cursor_changes: AtomicU64,
    tap_disabled: AtomicU64,
}

/// State the tap callback, the poll thread and the caller share.
pub(crate) struct Shared {
    options: InputOptions,
    /// One writer per track; `None` once that track is closed. The tap and
    /// the poller write to every open track; per-track records
    /// (`video_start`, `capture_frame`) go to one.
    writers: Mutex<Vec<Option<Writer<File>>>>,
    first_error: Mutex<Option<String>>,
    counts: Counts,
    /// The tap's mach port, for re-enabling it from the callback.
    tap_port: AtomicPtr<c_void>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn new(options: InputOptions, writers: Vec<Writer<File>>) -> Self {
        Self {
            options,
            writers: Mutex::new(writers.into_iter().map(Some).collect()),
            first_error: Mutex::new(None),
            counts: Counts::default(),
            tap_port: AtomicPtr::new(std::ptr::null_mut()),
        }
    }

    /// Appends a record. Keyboard records are dropped here when keys are
    /// off, whatever produced them.
    fn record(&self, t_host_ns: u64, event: Event) {
        if event.is_keyboard() && !self.options.keys {
            return;
        }
        let record = Record::new(t_host_ns, event);
        let mut writers = lock(&self.writers);
        for writer in writers.iter_mut().flatten() {
            if let Err(e) = writer.write(&record) {
                self.note_error(&e);
            }
        }
    }

    /// Appends a record to track `index` only (a no-op once it is closed).
    fn record_to(&self, index: usize, t_host_ns: u64, event: Event) {
        if event.is_keyboard() && !self.options.keys {
            return;
        }
        let mut writers = lock(&self.writers);
        let Some(Some(writer)) = writers.get_mut(index) else {
            return;
        };
        if let Err(e) = writer.write(&Record::new(t_host_ns, event)) {
            self.note_error(&e);
        }
    }

    fn flush(&self) {
        let mut writers = lock(&self.writers);
        for writer in writers.iter_mut().flatten() {
            if let Err(e) = writer.flush() {
                self.note_error(&e);
            }
        }
    }

    /// Takes track `index` out of the set: later records skip it.
    fn take(&self, index: usize) -> Option<Writer<File>> {
        lock(&self.writers).get_mut(index).and_then(Option::take)
    }

    fn note_error(&self, error: &std::io::Error) {
        let mut first = lock(&self.first_error);
        if first.is_none() {
            log::warn!("input track write failed: {error}");
            *first = Some(error.to_string());
        }
    }
}

/// Turns one tap event into a record.
///
/// # Safety
///
/// `event` must be a valid `CGEventRef` for the duration of the call.
pub(crate) unsafe fn handle_event(shared: &Shared, etype: u32, event: CGEventRef) {
    use sys::*;
    let options = shared.options;
    // SAFETY (all reads below): the caller guarantees `event` is valid;
    // the getters only read from it.
    let t = unsafe { CGEventGetTimestamp(event) };
    let location = || unsafe { CGEventGetLocation(event) };
    let int = |field| unsafe { CGEventGetIntegerValueField(event, field) };
    let flags = || unsafe { CGEventGetFlags(event) } as u32;
    match etype {
        EV_MOVED | EV_LDRAG | EV_RDRAG | EV_ODRAG => {
            let p = location();
            shared.counts.moves.fetch_add(1, Ordering::Relaxed);
            shared.record(
                t,
                Event::Move {
                    x: p.x as f32,
                    y: p.y as f32,
                },
            );
        }
        EV_LDOWN | EV_LUP | EV_RDOWN | EV_RUP | EV_ODOWN | EV_OUP if options.clicks => {
            let p = location();
            shared.counts.buttons.fetch_add(1, Ordering::Relaxed);
            shared.record(
                t,
                Event::Button {
                    button: int(F_BUTTON).clamp(0, 255) as u8,
                    down: matches!(etype, EV_LDOWN | EV_RDOWN | EV_ODOWN),
                    clicks: int(F_CLICK_STATE).clamp(0, 255) as u8,
                    x: p.x as f32,
                    y: p.y as f32,
                },
            );
        }
        EV_SCROLL if options.clicks => {
            let p = location();
            // SAFETY: as above.
            let (dx, dy) = unsafe {
                (
                    CGEventGetDoubleValueField(event, F_SCROLL_POINT_X),
                    CGEventGetDoubleValueField(event, F_SCROLL_POINT_Y),
                )
            };
            shared.counts.scrolls.fetch_add(1, Ordering::Relaxed);
            shared.record(
                t,
                Event::Scroll {
                    dx: dx as f32,
                    dy: dy as f32,
                    continuous: int(F_SCROLL_CONTINUOUS) != 0,
                    x: p.x as f32,
                    y: p.y as f32,
                },
            );
        }
        EV_KEYDOWN | EV_KEYUP if options.keys => {
            shared.counts.keys.fetch_add(1, Ordering::Relaxed);
            // The keycode goes into the file and nowhere else: never logged.
            shared.record(
                t,
                Event::Key {
                    keycode: int(F_KEYCODE).clamp(0, i64::from(u16::MAX)) as u16,
                    down: etype == EV_KEYDOWN,
                    repeat: int(F_AUTOREPEAT) != 0,
                    flags: flags(),
                },
            );
        }
        EV_FLAGS if options.keys => {
            shared.counts.keys.fetch_add(1, Ordering::Relaxed);
            shared.record(t, Event::Flags { flags: flags() });
        }
        _ => {}
    }
}

extern "C" fn tap_callback(
    _proxy: *mut c_void,
    etype: u32,
    event: CGEventRef,
    refcon: *mut c_void,
) -> CGEventRef {
    if refcon.is_null() {
        return event;
    }
    // A panic must not unwind into CoreGraphics.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `refcon` is `Arc::as_ptr` of the Shared that the tap
        // thread keeps alive until the tap is invalidated.
        let shared = unsafe { &*(refcon as *const Shared) };
        if etype == sys::EV_TAP_DISABLED_TIMEOUT || etype == sys::EV_TAP_DISABLED_USER {
            shared.counts.tap_disabled.fetch_add(1, Ordering::Relaxed);
            let port = shared.tap_port.load(Ordering::Acquire);
            if etype == sys::EV_TAP_DISABLED_TIMEOUT && !port.is_null() {
                // SAFETY: `port` is the live tap; it is cleared before the
                // port is released.
                unsafe { sys::CGEventTapEnable(port, true) };
            }
            return;
        }
        if event.is_null() {
            return;
        }
        // SAFETY: CoreGraphics passes a valid event for the callback's
        // duration.
        unsafe { handle_event(shared, etype, event) };
    }));
    event
}

fn mask(types: &[u32]) -> u64 {
    types.iter().fold(0u64, |m, t| m | (1u64 << t))
}

/// The tap's event mask for these options. Key events are only in it when
/// keys are on.
pub(crate) fn event_mask(options: InputOptions) -> u64 {
    use sys::*;
    let mut m = mask(&[EV_MOVED, EV_LDRAG, EV_RDRAG, EV_ODRAG]);
    if options.clicks {
        m |= mask(&[
            EV_LDOWN, EV_LUP, EV_RDOWN, EV_RUP, EV_ODOWN, EV_OUP, EV_SCROLL,
        ]);
    }
    if options.keys {
        m |= mask(&[EV_KEYDOWN, EV_KEYUP, EV_FLAGS]);
    }
    m
}

/// A CoreFoundation pointer handed between threads.
struct CfPtr(*mut c_void);
// SAFETY: CFRunLoopRef is thread-safe to retain, release and stop from
// another thread (CFRunLoopStop is documented for that use).
unsafe impl Send for CfPtr {}

struct TapThread {
    stop: Arc<AtomicBool>,
    run_loop: CfPtr,
    join: JoinHandle<()>,
}

impl TapThread {
    /// Starts the tap thread; `None` if the tap could not be created.
    fn start(shared: &Arc<Shared>) -> Option<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = channel::<Option<CfPtr>>();
        let thread_shared = Arc::clone(shared);
        let thread_stop = Arc::clone(&stop);
        let mask = event_mask(shared.options);
        let join = std::thread::Builder::new()
            .name("showoff-input-tap".into())
            .spawn(move || run_tap(thread_shared, thread_stop, mask, ready_tx))
            .map_err(|e| log::warn!("cannot start the input tap thread: {e}"))
            .ok()?;
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Some(run_loop)) => Some(Self {
                stop,
                run_loop,
                join,
            }),
            Ok(None) => {
                let _ = join.join();
                None
            }
            Err(_) => {
                // Never seen; leave the thread to notice the flag.
                stop.store(true, Ordering::Release);
                log::warn!("input tap did not start within 3 s");
                None
            }
        }
    }

    fn stop(self) {
        self.stop.store(true, Ordering::Release);
        // SAFETY: `run_loop` was retained by the tap thread for us and is
        // released only below, after the thread has finished with it.
        unsafe { sys::CFRunLoopStop(self.run_loop.0) };
        let _ = self.join.join();
        // SAFETY: balances the CFRetain in `run_tap`.
        unsafe { sys::CFRelease(self.run_loop.0) };
    }
}

fn run_tap(shared: Arc<Shared>, stop: Arc<AtomicBool>, mask: u64, ready: Sender<Option<CfPtr>>) {
    let refcon = Arc::as_ptr(&shared) as *mut c_void;
    // SAFETY: `tap_callback` matches CGEventTapCallBack and `refcon` stays
    // valid while this thread holds `shared` (until after invalidation).
    let port = unsafe {
        sys::CGEventTapCreate(
            sys::TAP_SESSION,
            sys::TAP_HEAD_INSERT,
            sys::TAP_LISTEN_ONLY,
            mask,
            tap_callback,
            refcon,
        )
    };
    if port.is_null() {
        let _ = ready.send(None);
        return;
    }
    // SAFETY: `port` is a valid mach port we own.
    let source = unsafe { sys::CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0) };
    if source.is_null() {
        // SAFETY: we own `port`.
        unsafe {
            sys::CFMachPortInvalidate(port);
            sys::CFRelease(port);
        }
        let _ = ready.send(None);
        return;
    }
    shared.tap_port.store(port, Ordering::Release);
    // SAFETY: this thread's run loop, the source just made and a
    // CoreFoundation constant mode; the run loop is retained so the
    // stopping thread can use it until it releases it.
    let run_loop = unsafe {
        let run_loop = sys::CFRunLoopGetCurrent();
        sys::CFRunLoopAddSource(run_loop, source, sys::kCFRunLoopCommonModes);
        sys::CGEventTapEnable(port, true);
        sys::CFRetain(run_loop);
        run_loop
    };
    let _ = ready.send(Some(CfPtr(run_loop)));
    while !stop.load(Ordering::Acquire) {
        // SAFETY: runs this thread's run loop; returns on CFRunLoopStop or
        // after the timeout.
        unsafe { sys::CFRunLoopRunInMode(sys::kCFRunLoopDefaultMode, 0.5, 0) };
    }
    shared
        .tap_port
        .store(std::ptr::null_mut(), Ordering::Release);
    // SAFETY: we own `port` and `source`; invalidating the port removes the
    // source and guarantees no further callbacks.
    unsafe {
        sys::CGEventTapEnable(port, false);
        sys::CFMachPortInvalidate(port);
        sys::CFRelease(source);
        sys::CFRelease(port);
    }
    drop(shared);
}

/// The poll thread: cursor image at 30 Hz, position at 60 Hz when there is
/// no tap, and the once-a-second flush.
fn run_poller(shared: Arc<Shared>, poll_position: bool, stop: Receiver<()>) {
    let hz = if poll_position {
        POSITION_POLL_HZ
    } else {
        CURSOR_POLL_HZ
    };
    let image_every = (hz / CURSOR_POLL_HZ).max(1);
    let tick = Duration::from_secs(1) / hz;
    let mut seen: HashSet<u64> = HashSet::new();
    let mut last_shape: Option<u64> = None;
    let mut last_pos: Option<(f32, f32)> = None;
    let mut last_flush = Instant::now();
    let mut next = Instant::now();
    let mut n: u32 = 0;
    loop {
        let t = sys::host_ns();
        if poll_position && let Some(p) = sys::cursor_position() {
            let pos = (p.x as f32, p.y as f32);
            if last_pos != Some(pos) {
                last_pos = Some(pos);
                shared.counts.moves.fetch_add(1, Ordering::Relaxed);
                shared.record(t, Event::Move { x: pos.0, y: pos.1 });
            }
        }
        if n.is_multiple_of(image_every) {
            poll_cursor_image(&shared, sys::host_ns(), &mut seen, &mut last_shape);
        }
        n = n.wrapping_add(1);
        if last_flush.elapsed() >= FLUSH_INTERVAL {
            shared.flush();
            last_flush = Instant::now();
        }
        next += tick;
        let now = Instant::now();
        if next < now {
            // Fell behind (machine asleep or busy): do not catch up in a burst.
            next = now + tick;
        }
        match stop.recv_timeout(next - now) {
            Err(RecvTimeoutError::Timeout) => {}
            _ => return,
        }
    }
}

fn poll_cursor_image(shared: &Shared, t: u64, seen: &mut HashSet<u64>, last: &mut Option<u64>) {
    objc2::rc::autoreleasepool(|_| {
        let Some((shape, png)) = cursor::snapshot(|id| !seen.contains(&id)) else {
            return;
        };
        if *last == Some(shape.id) {
            return;
        }
        if !seen.contains(&shape.id) {
            // A new image: store it once. If it could not be encoded, try
            // again on the next poll rather than name an image never defined.
            let Some(png) = png else {
                return;
            };
            seen.insert(shape.id);
            shared.counts.cursor_images.fetch_add(1, Ordering::Relaxed);
            shared.record(
                t,
                Event::CursorDef {
                    id: shape.id,
                    hot_x: shape.hot.0 as f32,
                    hot_y: shape.hot.1 as f32,
                    width_pt: shape.size_pt.0 as f32,
                    height_pt: shape.size_pt.1 as f32,
                    png,
                },
            );
        }
        *last = Some(shape.id);
        shared.counts.cursor_changes.fetch_add(1, Ordering::Relaxed);
        shared.record(t, Event::Cursor { id: shape.id });
    });
}

/// The tap and poll threads and the writers they share: one or several
/// tracks.
struct Engine {
    paths: Vec<PathBuf>,
    shared: Arc<Shared>,
    tap: Option<TapThread>,
    poller: Option<(Sender<()>, JoinHandle<()>)>,
    tap_ran: bool,
    started: Instant,
    /// Summaries of tracks closed early, by index.
    closed: Vec<Option<InputSummary>>,
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

impl Engine {
    fn start(paths: &[PathBuf], options: InputOptions, use_tap: bool) -> Result<Self, InputError> {
        let tb = sys::timebase();
        let header = Header::new(sys::host_ns(), (tb.numer, tb.denom), unix_ms());
        let mut writers = Vec::with_capacity(paths.len());
        for path in paths {
            let writer = File::create(path)
                .and_then(|file| Writer::new(file, &header))
                .map_err(|e| InputError::io(path, e))?;
            writers.push(writer);
        }
        let shared = Arc::new(Shared::new(options, writers));
        // Where the pointer is at the start, before any move.
        if let Some(p) = sys::cursor_position() {
            shared.counts.moves.fetch_add(1, Ordering::Relaxed);
            shared.record(
                sys::host_ns(),
                Event::Move {
                    x: p.x as f32,
                    y: p.y as f32,
                },
            );
        }
        let tap = if use_tap {
            TapThread::start(&shared)
        } else {
            None
        };
        let tap_ran = tap.is_some();
        let (stop_tx, stop_rx) = channel::<()>();
        let poll_shared = Arc::clone(&shared);
        let poll_position = !tap_ran;
        let poller = std::thread::Builder::new()
            .name("showoff-input-poll".into())
            .spawn(move || run_poller(poll_shared, poll_position, stop_rx));
        let poller = match poller {
            Ok(join) => (stop_tx, join),
            Err(e) => {
                if let Some(tap) = tap {
                    tap.stop();
                }
                return Err(InputError::Start(e.to_string()));
            }
        };
        Ok(Self {
            paths: paths.to_vec(),
            shared,
            tap,
            poller: Some(poller),
            tap_ran,
            started: Instant::now(),
            closed: vec![None; paths.len()],
        })
    }

    /// Flushes, syncs and closes one track.
    fn close(&mut self, index: usize) -> Result<InputSummary, InputError> {
        if let Some(Some(done)) = self.closed.get(index) {
            return Ok(done.clone());
        }
        let path = self
            .paths
            .get(index)
            .cloned()
            .ok_or_else(|| InputError::Start(format!("no input track {index}")))?;
        let (records, bytes) = match self.shared.take(index) {
            Some(mut writer) => {
                writer
                    .flush()
                    .and_then(|()| writer.get_ref().sync_all())
                    .map_err(|e| InputError::io(&path, e))?;
                (writer.records(), writer.bytes())
            }
            None => (0, 0),
        };
        let c = &self.shared.counts;
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let summary = InputSummary {
            path,
            records,
            bytes,
            moves: get(&c.moves),
            buttons: get(&c.buttons),
            scrolls: get(&c.scrolls),
            keys: get(&c.keys),
            cursor_images: get(&c.cursor_images),
            cursor_changes: get(&c.cursor_changes),
            tap: self.tap_ran,
            tap_disabled: get(&c.tap_disabled),
            write_error: lock(&self.shared.first_error).clone(),
            duration: self.started.elapsed(),
        };
        if let Some(slot) = self.closed.get_mut(index) {
            *slot = Some(summary.clone());
        }
        Ok(summary)
    }

    /// Stops both threads, then closes every track still open. The first
    /// error is returned after every track was tried.
    fn stop(&mut self) -> Result<Vec<InputSummary>, InputError> {
        if let Some(tap) = self.tap.take() {
            tap.stop();
        }
        if let Some((stop, join)) = self.poller.take() {
            drop(stop);
            let _ = join.join();
        }
        let mut out = Vec::with_capacity(self.paths.len());
        let mut first_err = None;
        for i in 0..self.paths.len() {
            match self.close(i) {
                Ok(s) => out.push(s),
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(out),
        }
    }
}

/// Records an input track until stopped. See the crate docs.
pub struct InputRecorder {
    engine: Engine,
    stopped: bool,
}

impl std::fmt::Debug for InputRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputRecorder")
            .field("path", &self.engine.paths.first())
            .field("options", &self.engine.shared.options)
            .field("tap", &self.engine.tap_ran)
            .finish_non_exhaustive()
    }
}

impl InputRecorder {
    /// Creates the track at `path` (replacing any file there) and starts
    /// recording.
    ///
    /// The event tap is created only when Input Monitoring is already
    /// granted, so this never shows a permission prompt; without it the
    /// position is polled and clicks, scrolls and keys are not recorded.
    pub fn start(path: impl AsRef<Path>, options: InputOptions) -> Result<Self, InputError> {
        let use_tap = permission_status() == Permission::Granted;
        Self::start_inner(path.as_ref(), options, use_tap)
    }

    /// Like [`InputRecorder::start`] but never creates the event tap: the
    /// cursor only, as a process without Input Monitoring records. For tests
    /// and diagnostics.
    pub fn start_without_tap(
        path: impl AsRef<Path>,
        options: InputOptions,
    ) -> Result<Self, InputError> {
        Self::start_inner(path.as_ref(), options, false)
    }

    fn start_inner(path: &Path, options: InputOptions, use_tap: bool) -> Result<Self, InputError> {
        Ok(Self {
            engine: Engine::start(&[path.to_owned()], options, use_tap)?,
            stopped: false,
        })
    }

    /// The options it records with.
    pub fn options(&self) -> InputOptions {
        self.engine.shared.options
    }

    /// Whether the event tap is running (false: cursor only).
    pub fn has_tap(&self) -> bool {
        self.engine.tap_ran
    }

    /// Writes where video time zero is: the first video frame's timestamp
    /// on the host clock.
    pub fn video_start(&self, first_pts_host_ns: u64) {
        self.engine
            .shared
            .record(first_pts_host_ns, Event::VideoStart { first_pts_host_ns });
    }

    /// Writes a mark now.
    pub fn mark(&self, mark: Mark) {
        self.mark_at(mark, sys::host_ns());
    }

    /// Writes a mark at a given host time (the recorder's own pause point,
    /// for instance).
    pub fn mark_at(&self, mark: Mark, t_host_ns: u64) {
        self.engine.shared.record(t_host_ns, Event::Mark(mark));
    }

    /// Writes what part of the screen the video shows from `t_host_ns` on
    /// (a frame's timestamp): at video start and whenever a recorded window
    /// moves or is resized. `showoff-record` reports it through
    /// `RecordEvents::capture_frame`.
    pub fn capture_frame(&self, t_host_ns: u64, frame: CaptureFrame) {
        self.engine
            .shared
            .record(t_host_ns, Event::CaptureFrame(frame));
    }

    /// Stops both threads, flushes and syncs the file, and says what was
    /// recorded. Fails only if the final flush or sync fails.
    pub fn stop(mut self) -> Result<InputSummary, InputError> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> Result<InputSummary, InputError> {
        self.stopped = true;
        let mut all = self.engine.stop()?;
        all.pop()
            .ok_or_else(|| InputError::Start("no input track".into()))
    }
}

impl Drop for InputRecorder {
    fn drop(&mut self) {
        if !self.stopped
            && let Err(e) = self.shutdown()
        {
            log::warn!("input track not closed cleanly: {e}");
        }
    }
}

/// One event tap and cursor poller feeding several input tracks: one per
/// live source of a show (wave 20261201054417 decision 4).
///
/// Pointer, click, scroll, key and cursor-image records go to every open
/// track, so each is a complete M2/M3 input track. `video_start` and
/// `capture_frame` go to one track: each source has its own first frame and
/// its own geometry. Marks ([`MultiInputRecorder::mark_at`]) go to all,
/// since a show pauses every source at once.
pub struct MultiInputRecorder {
    engine: Engine,
    stopped: bool,
}

impl std::fmt::Debug for MultiInputRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MultiInputRecorder")
            .field("paths", &self.engine.paths)
            .field("options", &self.engine.shared.options)
            .field("tap", &self.engine.tap_ran)
            .finish_non_exhaustive()
    }
}

impl MultiInputRecorder {
    /// Creates one track per path (replacing any file there) and starts
    /// recording into all of them. Tap rules as [`InputRecorder::start`]:
    /// created only when Input Monitoring is already granted.
    pub fn start(paths: &[PathBuf], options: InputOptions) -> Result<Self, InputError> {
        let use_tap = permission_status() == Permission::Granted;
        Self::start_inner(paths, options, use_tap)
    }

    /// Like [`MultiInputRecorder::start`] but never creates the event tap
    /// (cursor only).
    pub fn start_without_tap(paths: &[PathBuf], options: InputOptions) -> Result<Self, InputError> {
        Self::start_inner(paths, options, false)
    }

    fn start_inner(
        paths: &[PathBuf],
        options: InputOptions,
        use_tap: bool,
    ) -> Result<Self, InputError> {
        if paths.is_empty() {
            return Err(InputError::Start("no input track to record".into()));
        }
        Ok(Self {
            engine: Engine::start(paths, options, use_tap)?,
            stopped: false,
        })
    }

    /// Number of tracks (open or closed).
    pub fn len(&self) -> usize {
        self.engine.paths.len()
    }

    /// Always false: a recorder has at least one track.
    pub fn is_empty(&self) -> bool {
        self.engine.paths.is_empty()
    }

    /// The options it records with.
    pub fn options(&self) -> InputOptions {
        self.engine.shared.options
    }

    /// Whether the event tap is running (false: cursor only).
    pub fn has_tap(&self) -> bool {
        self.engine.tap_ran
    }

    /// Video time zero of track `index`'s source.
    pub fn video_start(&self, index: usize, first_pts_host_ns: u64) {
        self.engine.shared.record_to(
            index,
            first_pts_host_ns,
            Event::VideoStart { first_pts_host_ns },
        );
    }

    /// The capture geometry of track `index`'s source from `t_host_ns` on.
    pub fn capture_frame(&self, index: usize, t_host_ns: u64, frame: CaptureFrame) {
        self.engine
            .shared
            .record_to(index, t_host_ns, Event::CaptureFrame(frame));
    }

    /// Writes a mark at `t_host_ns` on every open track.
    pub fn mark_at(&self, mark: Mark, t_host_ns: u64) {
        self.engine.shared.record(t_host_ns, Event::Mark(mark));
    }

    /// Writes a mark now on every open track.
    pub fn mark(&self, mark: Mark) {
        self.mark_at(mark, sys::host_ns());
    }

    /// Writes a mark on track `index` only.
    pub fn mark_to(&self, index: usize, mark: Mark, t_host_ns: u64) {
        self.engine
            .shared
            .record_to(index, t_host_ns, Event::Mark(mark));
    }

    /// Closes track `index` early (its source ended): flushed, synced, and
    /// left out of later records. Calling it again returns the same summary.
    pub fn close(&mut self, index: usize) -> Result<InputSummary, InputError> {
        self.engine.close(index)
    }

    /// Stops the tap and poller and closes every track. Summaries are in
    /// track order (a track closed early keeps its summary from then). The
    /// counts (`moves`, `buttons`, …) are of the shared tap, the same in
    /// every summary; `records` and `bytes` are per track.
    pub fn stop(mut self) -> Result<Vec<InputSummary>, InputError> {
        self.stopped = true;
        self.engine.stop()
    }
}

impl Drop for MultiInputRecorder {
    fn drop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            if let Err(e) = self.engine.stop() {
                log::warn!("input tracks not closed cleanly: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::format::{self, kind};

    fn shared_into(path: &Path, options: InputOptions) -> Shared {
        let header = Header::new(sys::host_ns(), (125, 3), 0);
        let writer = Writer::new(File::create(path).unwrap(), &header).unwrap();
        Shared::new(options, vec![writer])
    }

    fn finish(shared: Shared, path: &Path) -> format::Track {
        shared.take(0).unwrap().flush().unwrap();
        format::read(path).unwrap()
    }

    /// Runs `handle_event` on synthetic events that are created, never
    /// posted: nothing reaches the system or any app.
    fn feed(shared: &Shared, keycode: u16) {
        use sys::*;
        let at = CGPoint { x: 10.0, y: 20.0 };
        // SAFETY: each event is created here, used, and released once.
        unsafe {
            let ev = |e: CGEventRef, etype: u32| {
                assert!(!e.is_null());
                handle_event(shared, etype, e);
                CFRelease(e);
            };
            ev(
                CGEventCreateMouseEvent(std::ptr::null(), EV_MOVED, at, 0),
                EV_MOVED,
            );
            ev(
                CGEventCreateMouseEvent(std::ptr::null(), EV_LDOWN, at, 0),
                EV_LDOWN,
            );
            ev(
                CGEventCreateMouseEvent(std::ptr::null(), EV_LUP, at, 0),
                EV_LUP,
            );
            // units 0 = pixels, one wheel, 3 px down.
            ev(
                CGEventCreateScrollWheelEvent2(std::ptr::null(), 0, 1, -3, 0, 0),
                EV_SCROLL,
            );
            ev(
                CGEventCreateKeyboardEvent(std::ptr::null(), keycode, true),
                EV_KEYDOWN,
            );
            ev(
                CGEventCreateKeyboardEvent(std::ptr::null(), keycode, false),
                EV_KEYUP,
            );
            ev(
                CGEventCreateKeyboardEvent(std::ptr::null(), 56, true),
                EV_FLAGS,
            );
        }
    }

    fn kinds(track: &format::Track) -> Vec<u8> {
        track.records.iter().map(|r| r.event.kind()).collect()
    }

    #[test]
    fn with_keys_off_no_key_record_is_ever_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.soit");
        let shared = shared_into(
            &path,
            InputOptions {
                clicks: true,
                keys: false,
            },
        );
        feed(&shared, 0x50);
        // Even a key event handed to `record` directly is dropped.
        shared.record(
            1,
            Event::Key {
                keycode: 0x50,
                down: true,
                repeat: false,
                flags: 0,
            },
        );
        shared.record(1, Event::Flags { flags: 0 });
        let track = finish(shared, &path);
        assert_eq!(
            kinds(&track),
            vec![kind::MOVE, kind::BUTTON, kind::BUTTON, kind::SCROLL]
        );
        assert!(track.records.iter().all(|r| !r.event.is_keyboard()));
        assert_eq!(
            event_mask(InputOptions {
                clicks: true,
                keys: false
            }) & (1 << sys::EV_KEYDOWN),
            0
        );
        assert_eq!(
            event_mask(InputOptions {
                clicks: true,
                keys: false
            }) & (1 << sys::EV_FLAGS),
            0
        );
    }

    #[test]
    fn with_keys_on_synthetic_keys_are_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.soit");
        let shared = shared_into(
            &path,
            InputOptions {
                clicks: true,
                keys: true,
            },
        );
        // A synthetic keycode (F19); no real keystroke is involved.
        feed(&shared, 0x50);
        let track = finish(shared, &path);
        assert_eq!(
            kinds(&track),
            vec![
                kind::MOVE,
                kind::BUTTON,
                kind::BUTTON,
                kind::SCROLL,
                kind::KEY,
                kind::KEY,
                kind::FLAGS
            ]
        );
        let keys: Vec<_> = track
            .records
            .iter()
            .filter_map(|r| match r.event {
                Event::Key { keycode, down, .. } => Some((keycode == 0x50, down)),
                _ => None,
            })
            .collect();
        assert_eq!(keys, vec![(true, true), (true, false)]);
        match &track.records[1].event {
            Event::Button {
                button, down, x, y, ..
            } => {
                assert_eq!((*button, *down, *x, *y), (0, true, 10.0, 20.0));
            }
            other => panic!("expected a button, got kind {}", other.kind()),
        }
        match &track.records[3].event {
            Event::Scroll { dy, .. } => assert!(*dy < 0.0),
            other => panic!("expected a scroll, got kind {}", other.kind()),
        }
    }

    #[test]
    fn with_clicks_off_only_moves_are_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.soit");
        let shared = shared_into(
            &path,
            InputOptions {
                clicks: false,
                keys: false,
            },
        );
        feed(&shared, 0x50);
        let track = finish(shared, &path);
        assert_eq!(kinds(&track), vec![kind::MOVE]);
        let m = event_mask(InputOptions {
            clicks: false,
            keys: false,
        });
        assert_eq!(m & (1 << sys::EV_LDOWN), 0);
        assert_ne!(m & (1 << sys::EV_MOVED), 0);
    }
}
