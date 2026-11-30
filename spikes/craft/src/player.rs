//! Spike 1 end to end (package -6): a preview player the Flutter spike loads as a cdylib.
//!
//! The render loop lives here, on one worker thread that owns the session, the wgpu device and
//! the IOSurface pool. The host gives it a "present" C function and a texture id; nothing else
//! crosses. Every entry point returns at once except `open` (builds the project) and the two
//! test probes.
//!
//! ```c
//! typedef struct SoCraftPlayer SoCraftPlayer;
//! // The host's sink: make `iosurface` (an IOSurfaceRef, BGRA) the current frame of `texture_id`.
//! typedef int32_t (*so_present_fn)(int64_t texture_id, const void *iosurface);
//!
//! SoCraftPlayer *so_craft_player_open(uint32_t w, uint32_t h, const char *still, const char *video);
//! SoCraftPlayer *so_craft_player_open_scaled(uint32_t w, uint32_t h, const char *still, const char *video, double scale_percent);
//! void    so_craft_player_set_sink(SoCraftPlayer *, so_present_fn present, int64_t texture_id);
//! void    so_craft_player_play(SoCraftPlayer *, double from_seconds, double fps);  // loops the timeline
//! void    so_craft_player_pause(SoCraftPlayer *);
//! void    so_craft_player_seek(SoCraftPlayer *, double seconds);   // render one frame, present it
//! uint64_t so_craft_player_seeks_done(SoCraftPlayer *);
//! void    so_craft_player_set_wait_gpu(SoCraftPlayer *, int32_t wait);  // default 1
//! char   *so_craft_player_stats(SoCraftPlayer *, int32_t reset);   // JSON; so_craft_string_free
//! char   *so_craft_player_sync_probe(SoCraftPlayer *, uint32_t frames);     // test only, blocks
//! int32_t so_craft_player_dump_png(SoCraftPlayer *, const char *path);      // test only, blocks
//! void    so_craft_string_free(char *);
//! void    so_craft_player_close(SoCraftPlayer *);
//! ```
use crate::ffi::SoCraftPreview;
use crate::{build_basic, exec, gpu_finish, save_png, secs, session};
use serde_json::{Value, json};
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type PresentFn = unsafe extern "C" fn(i64, *const c_void) -> i32;

enum Cmd {
    Sink(PresentFn, i64),
    Play(f64, f64),
    Pause,
    Seek(f64, Instant),
    WaitGpu(bool),
    SyncProbe(u32, Sender<Value>),
    DumpPng(String, Sender<bool>),
    Close,
}

#[derive(Default)]
struct Stats {
    rendered: u64,
    dropped: u64,
    late: u64,
    present_errors: u64,
    render_panics: u64,
    engine_ms: Vec<f64>,
    present_interval_ms: Vec<f64>,
    seek_ms: Vec<f64>,
    seek_engine_ms: Vec<f64>,
    since: Option<Instant>,
}

pub struct SoCraftPlayer {
    tx: Sender<Cmd>,
    stats: Arc<Mutex<Stats>>,
    seeks_done: Arc<AtomicU64>,
    info: Value,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn summary(v: &[f64]) -> Value {
    if v.is_empty() {
        return json!({"n": 0});
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let q = |p: f64| (s[((s.len() - 1) as f64 * p).round() as usize] * 100.0).round() / 100.0;
    let mean = (s.iter().sum::<f64>() / s.len() as f64 * 100.0).round() / 100.0;
    json!({"n": s.len(), "min": q(0.0), "median": q(0.5), "mean": mean, "p95": q(0.95), "p99": q(0.99), "max": q(1.0)})
}

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
}
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

struct Playing {
    start: Instant,
    from: f64,
    fps: f64,
    index: u64,
    last_present: Option<Instant>,
}

struct Worker {
    p: SoCraftPreview,
    duration: f64,
    sink: Option<(PresentFn, i64)>,
    wait_gpu: bool,
    stats: Arc<Mutex<Stats>>,
    seeks_done: Arc<AtomicU64>,
}

impl Worker {
    /// Render the frame at `t` seconds into the next pooled surface. Returns the engine time in
    /// ms (plan + decode + upload + composite + blit [+ GPU wait]) and whether it succeeded.
    fn render(&mut self, t: f64) -> (f64, bool) {
        let t0 = Instant::now();
        let wait = self.wait_gpu;
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.p.render_with(secs(t), wait);
        }))
        .is_ok();
        if !ok {
            self.stats.lock().unwrap().render_panics += 1;
        }
        (t0.elapsed().as_secs_f64() * 1000.0, ok)
    }

    /// Hand the surface last rendered to the host's sink.
    fn present(&mut self) {
        if let Some((present, id)) = self.sink {
            let surface: *const c_void = (&*self.p.last().surface as *const objc2_io_surface::IOSurfaceRef).cast();
            // SAFETY: the host's function, called with a live IOSurfaceRef the pool keeps alive.
            if unsafe { present(id, surface) } != 0 {
                self.stats.lock().unwrap().present_errors += 1;
            }
        }
    }

    fn frame(&mut self, t: f64) -> f64 {
        let (engine, ok) = self.render(t);
        if ok {
            self.present();
        }
        engine
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        // SAFETY: plain libc call on the current thread.
        unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
        let mut playing: Option<Playing> = None;
        loop {
            // Wait for the next frame deadline or the next command, whichever is first.
            let cmd = match &playing {
                Some(pl) => {
                    let deadline = pl.start + Duration::from_secs_f64(pl.index as f64 / pl.fps);
                    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                        Ok(c) => Some(c),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                None => match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                },
            };
            match cmd {
                Some(Cmd::Close) => return,
                Some(Cmd::Sink(f, id)) => self.sink = Some((f, id)),
                Some(Cmd::WaitGpu(w)) => self.wait_gpu = w,
                Some(Cmd::Pause) => playing = None,
                Some(Cmd::Play(from, fps)) => {
                    playing = Some(Playing { start: Instant::now(), from, fps, index: 0, last_present: None });
                    self.stats.lock().unwrap().since = Some(Instant::now());
                }
                Some(Cmd::Seek(mut t, mut requested)) => {
                    playing = None;
                    // Only the newest pending request matters while scrubbing.
                    while let Ok(next) = rx.try_recv() {
                        match next {
                            Cmd::Seek(t2, r2) => {
                                t = t2;
                                requested = r2;
                                self.seeks_done.fetch_add(1, Ordering::SeqCst);
                            }
                            Cmd::Close => return,
                            _ => {}
                        }
                    }
                    let engine = self.frame(t);
                    let mut s = self.stats.lock().unwrap();
                    s.seek_ms.push(requested.elapsed().as_secs_f64() * 1000.0);
                    s.seek_engine_ms.push(engine);
                    drop(s);
                    self.seeks_done.fetch_add(1, Ordering::SeqCst);
                }
                Some(Cmd::SyncProbe(n, reply)) => {
                    playing = None;
                    let _ = reply.send(self.sync_probe(n));
                }
                Some(Cmd::DumpPng(path, reply)) => {
                    let t = self.p.last();
                    save_png(&path, t.width, t.height, &t.read_rgba());
                    let _ = reply.send(true);
                }
                None => {
                    // Slot `index` starts now and is shown at its end: render during the slot,
                    // then hold the frame until the slot boundary so presents are evenly spaced
                    // whatever the engine time was (costs up to one frame of latency).
                    let pl = playing.as_ref().expect("timeout only while playing");
                    let period = 1.0 / pl.fps;
                    let show_at = pl.start + Duration::from_secs_f64((pl.index + 1) as f64 * period);
                    let t = (pl.from + pl.index as f64 * period) % self.duration;
                    let last_present = pl.last_present;
                    let (engine, ok) = self.render(t);
                    let done = Instant::now();
                    if let Some(wait) = show_at.checked_duration_since(done) {
                        std::thread::sleep(wait);
                    }
                    if ok {
                        self.present();
                    }
                    let now = Instant::now();
                    let pl = playing.as_mut().expect("still playing");
                    let mut s = self.stats.lock().unwrap();
                    s.rendered += 1;
                    s.engine_ms.push(engine);
                    if let Some(prev) = last_present {
                        s.present_interval_ms.push((now - prev).as_secs_f64() * 1000.0);
                    }
                    // Late: the engine had not finished when the frame was due on screen.
                    if done > show_at {
                        s.late += 1;
                    }
                    pl.last_present = Some(now);
                    // Timeline time follows the wall clock: skip slots that have already ended.
                    let due = ((now - pl.start).as_secs_f64() / period).floor() as u64;
                    let next = (pl.index + 1).max(due);
                    s.dropped += next - (pl.index + 1);
                    pl.index = next;
                }
            }
        }
    }

    /// Is the surface complete when `render` returns without waiting for the GPU? Reads a few
    /// pixels straight after an un-waited render and again after the GPU has finished.
    fn sync_probe(&mut self, frames: u32) -> Value {
        let (w, h) = (self.p.last().width, self.p.last().height);
        let pts: Vec<(u32, u32)> = (1..=8).flat_map(|i| [(w * i / 9, h / 3), (w * i / 9, h * 2 / 3)]).collect();
        let (mut stale_frames, mut nowait_ms, mut wait_ms) = (0u32, vec![], vec![]);
        for i in 0..frames {
            let t = 0.5 + i as f64 / 60.0;
            let t0 = Instant::now();
            self.p.render_with(secs(t % self.duration), false);
            nowait_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            let early = self.p.last().read_pixels(&pts);
            gpu_finish(&self.p.g);
            wait_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            let settled = self.p.last().read_pixels(&pts);
            if early != settled {
                stale_frames += 1;
            }
        }
        json!({"frames": frames, "framesNotReadyAtReturnWithoutWait": stale_frames,
               "renderNoWaitMs": summary(&nowait_ms), "renderThenGpuFinishedMs": summary(&wait_ms)})
    }
}

fn cstr(p: *const c_char) -> String {
    // SAFETY: callers pass NUL-terminated strings.
    unsafe { CStr::from_ptr(p).to_string_lossy().into_owned() }
}

fn to_c(v: &Value) -> *mut c_char {
    CString::new(v.to_string()).map(CString::into_raw).unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `still` and `video` are NUL-terminated UTF-8 paths. Blocks while the project is built.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_craft_player_open(w: u32, h: u32, still: *const c_char, video: *const c_char) -> *mut SoCraftPlayer {
    // Same edit as -2's still (`out/iosurface_*.png`): the video at 60 % over the still.
    unsafe { so_craft_player_open_scaled(w, h, still, video, 60.0) }
}

/// As `so_craft_player_open`, with the video clip's Motion scale in percent.
///
/// # Safety
/// As `so_craft_player_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_craft_player_open_scaled(w: u32, h: u32, still: *const c_char, video: *const c_char, scale: f64) -> *mut SoCraftPlayer {
    let (still, video) = (cstr(still), cstr(video));
    let (tx, rx) = channel::<Cmd>();
    let (ready_tx, ready_rx) = channel::<Option<Value>>();
    let stats = Arc::new(Mutex::new(Stats::default()));
    let seeks_done = Arc::new(AtomicU64::new(0));
    let (stats2, seeks2) = (Arc::clone(&stats), Arc::clone(&seeks_done));
    // Everything GPU- and session-related is created on, and never leaves, the worker thread.
    let thread = std::thread::Builder::new().name("so-craft-player".into()).spawn(move || {
        let t0 = Instant::now();
        let built = std::panic::catch_unwind(|| {
            let mut s = session();
            let duration = 5.0;
            let b = build_basic(&mut s, w, h, 60.0, &still, &video, duration);
            exec(&mut s, "effects.setParam", json!({"clip": b.video_clip, "effect": "motion", "param": "scale", "value": scale}));
            (SoCraftPreview::new(s, b.seq, w, h), duration)
        });
        let Ok((mut p, duration)) = built else {
            let _ = ready_tx.send(None);
            return;
        };
        let a = p.g.adapter.get_info();
        let registry_id = {
            use objc2_metal::MTLDevice;
            // SAFETY: the device is on Metal (the preview could not have been built otherwise).
            let hal = unsafe { p.g.device.as_hal::<wgpu_hal::api::Metal>() }.expect("metal");
            hal.raw_device().registryID()
        };
        let first = Instant::now();
        p.render_with(secs(0.0), true);
        let info = json!({"adapter": a.name, "backend": format!("{:?}", a.backend), "deviceType": format!("{:?}", a.device_type),
                          "metalRegistryID": registry_id, "openMs": t0.elapsed().as_secs_f64() * 1000.0,
                          "firstFrameMs": first.elapsed().as_secs_f64() * 1000.0, "width": w, "height": h, "durationS": duration});
        let _ = ready_tx.send(Some(info));
        Worker { p, duration, sink: None, wait_gpu: true, stats: stats2, seeks_done: seeks2 }.run(rx);
    });
    let Ok(thread) = thread else { return std::ptr::null_mut() };
    match ready_rx.recv() {
        Ok(Some(info)) => Box::into_raw(Box::new(SoCraftPlayer { tx, stats, seeks_done, info, thread: Some(thread) })),
        _ => std::ptr::null_mut(),
    }
}

fn send(p: *mut SoCraftPlayer, c: Cmd) {
    // SAFETY: `p` is null or a live handle from `so_craft_player_open`.
    if let Some(p) = unsafe { p.as_ref() } {
        let _ = p.tx.send(c);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn so_craft_player_set_sink(p: *mut SoCraftPlayer, present: PresentFn, texture_id: i64) {
    send(p, Cmd::Sink(present, texture_id));
}
#[unsafe(no_mangle)]
pub extern "C" fn so_craft_player_play(p: *mut SoCraftPlayer, from_seconds: f64, fps: f64) {
    send(p, Cmd::Play(from_seconds, fps));
}
#[unsafe(no_mangle)]
pub extern "C" fn so_craft_player_pause(p: *mut SoCraftPlayer) {
    send(p, Cmd::Pause);
}
#[unsafe(no_mangle)]
pub extern "C" fn so_craft_player_seek(p: *mut SoCraftPlayer, seconds: f64) {
    send(p, Cmd::Seek(seconds, Instant::now()));
}
#[unsafe(no_mangle)]
pub extern "C" fn so_craft_player_set_wait_gpu(p: *mut SoCraftPlayer, wait: i32) {
    send(p, Cmd::WaitGpu(wait != 0));
}
#[unsafe(no_mangle)]
pub extern "C" fn so_craft_player_seeks_done(p: *mut SoCraftPlayer) -> u64 {
    // SAFETY: as `send`.
    unsafe { p.as_ref() }.map(|p| p.seeks_done.load(Ordering::SeqCst)).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn so_craft_player_stats(p: *mut SoCraftPlayer, reset: i32) -> *mut c_char {
    // SAFETY: as `send`.
    let Some(p) = (unsafe { p.as_ref() }) else { return std::ptr::null_mut() };
    let mut s = p.stats.lock().unwrap();
    let elapsed = s.since.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
    let v = json!({
        "info": p.info, "elapsedS": elapsed, "rendered": s.rendered, "dropped": s.dropped, "late": s.late,
        "presentErrors": s.present_errors, "renderPanics": s.render_panics,
        "renderedPerS": if elapsed > 0.0 { (s.rendered as f64 / elapsed * 10.0).round() / 10.0 } else { 0.0 },
        "engineMs": summary(&s.engine_ms), "presentIntervalMs": summary(&s.present_interval_ms),
        "seekRequestToPresentMs": summary(&s.seek_ms), "seekEngineMs": summary(&s.seek_engine_ms),
        "seekRaw": s.seek_ms.iter().map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>(),
    });
    if reset != 0 {
        *s = Stats { since: Some(Instant::now()), ..Stats::default() };
    }
    to_c(&v)
}

#[unsafe(no_mangle)]
pub extern "C" fn so_craft_player_sync_probe(p: *mut SoCraftPlayer, frames: u32) -> *mut c_char {
    let (tx, rx) = channel();
    send(p, Cmd::SyncProbe(frames, tx));
    rx.recv().map(|v| to_c(&v)).unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `path` is a NUL-terminated UTF-8 path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_craft_player_dump_png(p: *mut SoCraftPlayer, path: *const c_char) -> i32 {
    let (tx, rx) = channel();
    send(p, Cmd::DumpPng(cstr(path), tx));
    if rx.recv().unwrap_or(false) { 0 } else { -1 }
}

/// # Safety
/// `s` came from one of the functions above.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_craft_string_free(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: the caller's contract.
        drop(unsafe { CString::from_raw(s) });
    }
}

/// # Safety
/// `p` came from `so_craft_player_open` and is not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_craft_player_close(p: *mut SoCraftPlayer) {
    if p.is_null() {
        return;
    }
    // SAFETY: the caller's contract.
    let mut p = unsafe { Box::from_raw(p) };
    let _ = p.tx.send(Cmd::Close);
    if let Some(t) = p.thread.take() {
        let _ = t.join();
    }
}
