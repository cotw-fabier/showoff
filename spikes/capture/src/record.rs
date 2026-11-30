//! `record`: SCStream (display, native pixels, 60 fps, no cursor) ->
//! AVAssetWriter (hardware HEVC, fragmented), optional mic + system audio as
//! two tracks, optional input track, optional pause.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use screencapturekit::cm::SCFrameStatus;
use screencapturekit::prelude::*;

use crate::input;
use crate::mux::{Append, Container, Mux, MuxConfig, Track};
use crate::sys::{self, host_ns, RawCMTime, RawTimingInfo};

pub static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: i32) {
    STOP.store(true, Ordering::SeqCst);
}

pub fn install_signals() {
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as usize);
        libc::signal(libc::SIGTERM, on_signal as *const () as usize);
    }
}

pub type Args = HashMap<String, String>;
pub fn arg<T: std::str::FromStr>(a: &Args, k: &str, d: T) -> T {
    a.get(k).and_then(|v| v.parse().ok()).unwrap_or(d)
}
pub fn args_s(a: &Args, k: &str, d: &str) -> String {
    a.get(k).cloned().unwrap_or_else(|| d.to_string())
}

pub fn pick_display(content: &SCShareableContent, which: &str) -> Result<SCDisplay, String> {
    let displays = content.displays();
    let main_id = unsafe { sys::CGMainDisplayID() };
    let found = match which {
        "main" => displays.iter().find(|d| d.display_id() == main_id),
        "builtin" => displays.iter().find(|d| sys::display_info(d.display_id()).builtin),
        "other" => displays.iter().find(|d| d.display_id() != main_id),
        n => n.parse::<usize>().ok().and_then(|i| displays.get(i)),
    };
    found.cloned().ok_or_else(|| format!("no display '{which}'"))
}

fn pts_ns(t: screencapturekit::cm::CMTime) -> i64 {
    if t.timescale == 0 {
        return 0;
    }
    ((t.value as i128) * 1_000_000_000 / (t.timescale as i128)) as i64
}

#[derive(Default)]
struct Stats {
    status: HashMap<String, u64>,
    complete_pts: Vec<i64>,
    arrival_lag_ns: Vec<i64>,
    appended: u64,
    not_ready: u64,
    failed: u64,
    fail_msg: Option<String>,
    audio_appended: u64,
    mic_appended: u64,
    audio_not_ready: u64,
    audio_early: u64,
    first_append_host_ns: u64,
    first_pts_ns: i64,
    first_sample_host_ns: u64,
    pts_timescale: i32,
    paused_dropped: u64,
}

struct Rec {
    mux: Mux,
    st: Stats,
    done: bool,
    // pause support
    paused: bool,
    offset_ns: i64,
    pause_began_pts: i64,
    need_resume_anchor: bool,
    last_video_pts: i64,
    shared: Option<Arc<input::Shared>>,
    /// kill-test aid: span of appended video (ns) rewritten in place per frame
    sidecar: Option<std::fs::File>,
    /// constant rebase applied from the first frame (segment mode: PTS -> 0)
    base_offset_ns: i64,
}

/// Returns a +1 retained copy of `sb` with all timestamps shifted by -offset.
/// Shares the pixel buffer / audio data with the original: no media copy.
unsafe fn retime(sb: *mut std::ffi::c_void, offset_ns: i64) -> Option<*mut std::ffi::c_void> {
    let mut info: RawTimingInfo = std::mem::zeroed();
    if sys::CMSampleBufferGetSampleTimingInfo(sb, 0, &mut info) != 0 {
        return None;
    }
    let shift = |t: RawCMTime| -> RawCMTime {
        if t.flags & 1 == 0 || t.timescale == 0 {
            return t;
        }
        let d = (offset_ns as i128 * t.timescale as i128 / 1_000_000_000) as i64;
        RawCMTime { value: t.value - d, ..t }
    };
    info.pts = shift(info.pts);
    info.dts = shift(info.dts);
    let mut out = std::ptr::null_mut();
    if sys::CMSampleBufferCreateCopyWithNewTiming(std::ptr::null(), sb, 1, &info, &mut out) != 0 {
        return None;
    }
    Some(out)
}

impl Rec {
    fn on_sample(&mut self, sb: CMSampleBuffer, ty: SCStreamOutputType) {
        if self.done {
            return;
        }
        let now = host_ns();
        let raw = sb.as_ptr();
        let pts = sb.presentation_timestamp();
        let p_ns = pts_ns(pts);
        match ty {
            SCStreamOutputType::Screen => {
                if self.st.first_sample_host_ns == 0 {
                    self.st.first_sample_host_ns = now;
                }
                let status = sb.frame_status();
                let name = match status {
                    Some(s) => format!("{s:?}"),
                    None => "None".into(),
                };
                *self.st.status.entry(name).or_insert(0) += 1;
                if status != Some(SCFrameStatus::Complete) {
                    return;
                }
                if self.st.complete_pts.is_empty() {
                    unsafe {
                        let pb = sys::CMSampleBufferGetImageBuffer(raw);
                        let fmt = sys::CVPixelBufferGetPixelFormatType(pb).to_be_bytes();
                        println!(
                            "first frame: pixel buffer {}x{} format='{}' IOSurface-backed={}",
                            sys::CVPixelBufferGetWidth(pb),
                            sys::CVPixelBufferGetHeight(pb),
                            String::from_utf8_lossy(&fmt),
                            !sys::CVPixelBufferGetIOSurface(pb).is_null()
                        );
                    }
                }
                self.st.complete_pts.push(p_ns);
                self.st.arrival_lag_ns.push(now as i64 - p_ns);
                self.st.pts_timescale = pts.timescale;
                if self.paused {
                    self.st.paused_dropped += 1;
                    return;
                }
                if self.need_resume_anchor {
                    // first frame after resume: close the gap, keep one frame interval
                    let frame = (1e9 / self.mux.cfg.fps) as i64;
                    self.offset_ns += p_ns - self.last_video_pts - frame;
                    self.need_resume_anchor = false;
                }
                if !self.mux.session_started {
                    let mut t = RawCMTime { value: pts.value, timescale: pts.timescale, flags: pts.flags, epoch: pts.epoch };
                    if self.mux.cfg.container == Container::Seg {
                        // Segment output keeps source timestamps, so rebase to zero
                        // ourselves (timing-only copy, media is shared).
                        self.base_offset_ns = p_ns;
                        self.offset_ns = p_ns;
                        t.value = 0;
                    }
                    if let Err(e) = self.mux.begin(t) {
                        self.st.failed += 1;
                        self.st.fail_msg.get_or_insert(e);
                        return;
                    }
                    self.st.first_pts_ns = p_ns;
                    if let Some(sh) = &self.shared {
                        sh.rec(input::K_VIDEO_START, now, &(p_ns as u64).to_le_bytes());
                    }
                }
                self.last_video_pts = p_ns;
                let r = self.append(Track::Video, raw);
                match r {
                    Append::Ok => {
                        if self.st.appended == 0 {
                            self.st.first_append_host_ns = host_ns();
                        }
                        self.st.appended += 1;
                        if let Some(f) = &self.sidecar {
                            use std::os::unix::fs::FileExt;
                            let txt = format!("{:>16} {:>8}\n", p_ns - (self.offset_ns - self.base_offset_ns) - self.st.first_pts_ns, self.st.appended);
                            let _ = f.write_at(txt.as_bytes(), 0);
                        }
                    }
                    Append::NotReady => self.st.not_ready += 1,
                    Append::Failed(e) => {
                        self.st.failed += 1;
                        self.st.fail_msg.get_or_insert(e);
                    }
                }
            }
            SCStreamOutputType::Audio | SCStreamOutputType::Microphone => {
                let track = if ty == SCStreamOutputType::Audio { Track::SysAudio } else { Track::Mic };
                if !self.mux.has(track) || self.paused || self.need_resume_anchor {
                    return;
                }
                if !self.mux.session_started || p_ns < self.st.first_pts_ns {
                    self.st.audio_early += 1;
                    return;
                }
                match self.append(track, raw) {
                    Append::Ok => {
                        if track == Track::SysAudio {
                            self.st.audio_appended += 1
                        } else {
                            self.st.mic_appended += 1
                        }
                    }
                    Append::NotReady => self.st.audio_not_ready += 1,
                    Append::Failed(e) => {
                        self.st.failed += 1;
                        self.st.fail_msg.get_or_insert(e);
                    }
                }
            }
        }
    }

    fn append(&mut self, t: Track, raw: *mut std::ffi::c_void) -> Append {
        if self.offset_ns == 0 {
            return self.mux.append(t, raw);
        }
        unsafe {
            match retime(raw, self.offset_ns) {
                Some(copy) => {
                    let r = self.mux.append(t, copy);
                    sys::CFRelease(copy);
                    r
                }
                None => Append::Failed("retime failed".into()),
            }
        }
    }
}

pub fn pct(v: &mut [i64], p: f64) -> i64 {
    if v.is_empty() {
        return 0;
    }
    v.sort_unstable();
    v[((v.len() - 1) as f64 * p).round() as usize]
}

pub fn run(a: &Args) -> Result<(), String> {
    install_signals();
    let out = args_s(a, "out", "out/rec.mp4");
    let secs: f64 = arg(a, "secs", 10.0);
    let fps: f64 = arg(a, "fps", 60.0);
    let container = match args_s(a, "container", "mp4").as_str() {
        "mov" => Container::Mov,
        "seg" => Container::Seg,
        _ => Container::Mp4,
    };
    let want_audio = arg(a, "audio", 0) == 1;
    let want_mic = arg(a, "mic", 0) == 1;
    let cursor = arg(a, "cursor", 0) == 1;
    let pause_at: f64 = arg(a, "pause_at", 0.0);
    let pause_for: f64 = arg(a, "pause_for", 0.0);
    let input_path = a.get("input").cloned();
    let pix = args_s(a, "pix", "420v");

    println!(
        "perm screen_preflight={} listen_preflight={}",
        unsafe { sys::CGPreflightScreenCaptureAccess() },
        unsafe { sys::CGPreflightListenEventAccess() }
    );

    // ---- everything from here to the first appended frame is "start latency"
    let t_call = host_ns();
    let content = SCShareableContent::get().map_err(|e| format!("SCShareableContent: {e}"))?;
    let t_content = host_ns();
    let display = pick_display(&content, &args_s(a, "display", "main"))?;
    let di = sys::display_info(display.display_id());
    let (w, h) = (arg(a, "width", di.px_w), arg(a, "height", di.px_h));
    println!(
        "display id={} points={}x{} origin=({},{}) pixels={}x{} refresh_hz={} builtin={} main={}",
        di.id, di.bounds.size.width, di.bounds.size.height, di.bounds.origin.x, di.bounds.origin.y, w, h, di.hz, di.builtin, di.main
    );

    let filter = SCContentFilter::create()
        .with_display(&display)
        .with_excluding_windows(&[])
        .build()
        .map_err(|e| format!("filter: {e}"))?;
    let mut cfg = SCStreamConfiguration::new()
        .with_width(w as u32)
        .with_height(h as u32)
        .with_pixel_format(if pix == "bgra" { PixelFormat::BGRA } else { PixelFormat::YCbCr_420v })
        .with_shows_cursor(cursor)
        .with_fps(fps as u32)
        .with_queue_depth(arg(a, "queue", 8u32));
    if want_audio || want_mic {
        cfg = cfg
            .with_captures_audio(want_audio)
            .with_sample_rate(48000)
            .with_channel_count(2)
            .with_excludes_current_process_audio(true);
    }
    if want_mic {
        cfg = cfg.with_captures_microphone(true).map_err(|e| e.to_string())?;
    }

    let mux = Mux::new(MuxConfig {
        path: out.clone(),
        container,
        width: w,
        height: h,
        fps,
        bitrate: arg(a, "bitrate", 16_000_000i64),
        frag_s: arg(a, "frag", 1.0),
        initial_frag_s: arg(a, "ifrag", 0.0),
        keyint_s: arg(a, "keyint", 1.0),
        h264: arg(a, "h264", 0) == 1,
        sys_audio: want_audio,
        mic: want_mic,
        require_hw: arg(a, "hw", 1) == 1,
    })?;
    for n in &mux.notes {
        println!("mux note: {n}");
    }
    let t_writer = host_ns();

    // input track
    let shared = match &input_path {
        Some(p) => {
            let tr = input::Track::create(p).map_err(|e| e.to_string())?;
            let sh = input::Shared::new(Some(tr));
            sh.record_keycodes.store(arg(a, "keycodes", 0) == 1, Ordering::Relaxed);
            Some(sh)
        }
        None => None,
    };
    let tap = shared.as_ref().map(|sh| input::start_tap(sh.clone(), input::mouse_mask() | input::key_mask()));
    if let Some(t) = &tap {
        println!("input tap created={}", t.created);
    }
    let mut poller = input::CursorPoller::new();

    let rec = Arc::new(Mutex::new(Rec {
        mux,
        st: Stats::default(),
        done: false,
        paused: false,
        offset_ns: 0,
        pause_began_pts: 0,
        need_resume_anchor: false,
        last_video_pts: 0,
        shared: shared.clone(),
        base_offset_ns: 0,
        sidecar: a.get("sidecar").and_then(|p| std::fs::File::create(p).ok()),
    }));

    let queue = DispatchQueue::new("spike.capture.samples", DispatchQoS::UserInteractive);
    let mut stream = SCStream::new(&filter, &cfg).map_err(|e| format!("SCStream::new: {e}"))?;
    let mut types = vec![SCStreamOutputType::Screen];
    if want_audio {
        types.push(SCStreamOutputType::Audio);
    }
    if want_mic {
        types.push(SCStreamOutputType::Microphone);
    }
    for ty in types {
        let r = rec.clone();
        stream
            .add_output_handler_with_queue(
                move |sb: CMSampleBuffer, t: SCStreamOutputType| r.lock().unwrap().on_sample(sb, t),
                ty,
                Some(&queue),
            )
            .map_err(|e| format!("add_output_handler {ty}: {e}"))?;
    }
    let t_start_call = host_ns();
    stream.start_capture().map_err(|e| format!("start_capture: {e}"))?;
    let t_started = host_ns();
    let u0 = sys::usage();

    // ---- run
    let wall0 = std::time::Instant::now();
    let mut next_report = 1.0;
    let mut max_fp = 0u64;
    let mut max_rss = 0u64;
    let mut announced_first = false;
    let mut pause_state = 0; // 0 = not yet, 1 = paused, 2 = resumed
    let stim = arg(a, "stim", 0) == 1;
    let mut stim_state = 0;
    let mut stim_orig = sys::CGPoint::default();
    while !STOP.load(Ordering::SeqCst) {
        let el = wall0.elapsed().as_secs_f64();
        if el >= secs {
            break;
        }
        if let Some(sh) = &shared {
            poller.tick(sh, tap.as_ref().map(|t| !t.created).unwrap_or(true));
        }
        if stim && el >= 1.0 && stim_state < 2 {
            // trace a small circle with posted mouse-moved events, then put the pointer back
            if stim_state == 0 {
                stim_orig = sys::cursor_pos();
                stim_state = 1;
            }
            if el < 3.0 {
                let ang = (el - 1.0) * std::f64::consts::PI * 2.0;
                let p = sys::CGPoint { x: stim_orig.x + 80.0 * ang.cos() - 80.0, y: stim_orig.y + 80.0 * ang.sin() };
                unsafe {
                    let ev = sys::CGEventCreateMouseEvent(std::ptr::null(), sys::EV_MOVED, p, 0);
                    sys::CGEventPost(sys::TAP_HID, ev);
                    sys::CFRelease(ev);
                }
            } else {
                unsafe { sys::CGWarpMouseCursorPosition(stim_orig) };
                stim_state = 2;
            }
        }
        if pause_for > 0.0 {
            if pause_state == 0 && el >= pause_at {
                let mut r = rec.lock().unwrap();
                r.paused = true;
                r.pause_began_pts = r.last_video_pts;
                pause_state = 1;
                if let Some(sh) = &shared {
                    sh.rec(input::K_MARK, host_ns(), b"\x05pause");
                }
                println!("PAUSE at {el:.2}s");
            } else if pause_state == 1 && el >= pause_at + pause_for {
                let mut r = rec.lock().unwrap();
                r.paused = false;
                r.need_resume_anchor = true;
                pause_state = 2;
                if let Some(sh) = &shared {
                    sh.rec(input::K_MARK, host_ns(), b"\x06resume");
                }
                println!("RESUME at {el:.2}s");
            }
        }
        if !announced_first {
            let r = rec.lock().unwrap();
            if r.st.appended > 0 {
                announced_first = true;
                let unix_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
                let since = (host_ns() - r.st.first_append_host_ns) as f64 / 1e6;
                println!("FIRST_FRAME_UNIX_MS {}", unix_ms as f64 - since);
            }
        }
        if el >= next_report {
            next_report += 1.0;
            let u = sys::usage();
            max_fp = max_fp.max(u.footprint);
            max_rss = max_rss.max(u.rss);
            let r = rec.lock().unwrap();
            println!(
                "t={:5.1}s appended={} not_ready={} failed={} sys_audio={} mic={} footprint_mb={:.1} rss_mb={:.1} file_bytes={}",
                el,
                r.st.appended,
                r.st.not_ready,
                r.st.failed,
                r.st.audio_appended,
                r.st.mic_appended,
                u.footprint as f64 / 1048576.0,
                u.rss as f64 / 1048576.0,
                std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0)
            );
            if let Some(sh) = &shared {
                sh.flush();
            }
        }
        std::thread::sleep(Duration::from_micros(if shared.is_some() { 16_000 } else { 20_000 }));
    }

    // ---- stop: everything from here to the file being closed is "stop latency"
    let u1 = sys::usage();
    let wall = wall0.elapsed().as_secs_f64();
    let t_stop_call = host_ns();
    let stop_res = stream.stop_capture();
    let t_stream_stopped = host_ns();
    let fin = {
        let mut r = rec.lock().unwrap();
        r.done = true;
        r.mux.finish()
    };
    let t_closed = host_ns();
    if let Some(t) = tap {
        t.stop();
    }
    if let Some(sh) = &shared {
        sh.flush();
    }
    drop(stream);

    let ms = |a: u64, b: u64| (b as f64 - a as f64) / 1e6;
    let mut r = rec.lock().unwrap();
    for n in &r.mux.notes {
        println!("mux note: {n}");
    }
    let st = &mut r.st;
    println!("--- result");
    println!("stop_capture={stop_res:?} finish={fin:?}");
    println!("out={out} bytes={}", std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0));
    println!("status_counts={:?}", {
        let mut v: Vec<_> = st.status.iter().collect();
        v.sort();
        v
    });
    let n = st.complete_pts.len();
    if n >= 2 {
        let first = st.complete_pts[0];
        let last = st.complete_pts[n - 1];
        let span = (last - first) as f64 / 1e9;
        let expected = (span * fps).round() as i64 + 1;
        let idle: u64 = st.status.get("Idle").copied().unwrap_or(0);
        let frame_ns = 1e9 / fps;
        let mut gaps: Vec<i64> = st.complete_pts.windows(2).map(|w| w[1] - w[0]).collect();
        let long = gaps.iter().filter(|g| **g as f64 > 1.5 * frame_ns).count();
        let missed: i64 = gaps.iter().map(|g| ((*g as f64 / frame_ns).round() as i64 - 1).max(0)).sum();
        println!("pts_timescale={} first_pts_s={:.6} span_s={span:.3}", st.pts_timescale, first as f64 / 1e9);
        println!(
            "frames complete={n} idle={idle} expected_at_{fps}fps={expected} complete_pct={:.2} not_delivered(expected-complete-idle)={}",
            n as f64 * 100.0 / expected as f64,
            expected - n as i64 - idle as i64
        );
        println!(
            "frame gaps: >1.5 intervals={long} missed_slots_total={missed} gap_ms p50={:.2} p99={:.2} max={:.2}",
            pct(&mut gaps, 0.5) as f64 / 1e6,
            pct(&mut gaps, 0.99) as f64 / 1e6,
            pct(&mut gaps, 1.0) as f64 / 1e6
        );
        let mut hist: HashMap<i64, u64> = HashMap::new();
        for g in &gaps {
            *hist.entry((*g as f64 / 1e5).round() as i64).or_insert(0) += 1;
        }
        let mut hv: Vec<_> = hist.into_iter().collect();
        hv.sort_by(|a, b| b.1.cmp(&a.1));
        println!(
            "gap histogram (ms: count): {}",
            hv.iter().take(8).map(|(k, c)| format!("{:.1}: {c}", *k as f64 / 10.0)).collect::<Vec<_>>().join(", ")
        );
        println!("effective fps = {:.2}", (n - 1) as f64 / span);
        println!(
            "arrival lag (callback host time - PTS) ms p50={:.2} p99={:.2} max={:.2}",
            pct(&mut st.arrival_lag_ns, 0.5) as f64 / 1e6,
            pct(&mut st.arrival_lag_ns, 0.99) as f64 / 1e6,
            pct(&mut st.arrival_lag_ns, 1.0) as f64 / 1e6
        );
    }
    println!(
        "video appended={} dropped_not_ready={} failed={} paused_dropped={} drop_pct_of_complete={:.3}",
        st.appended,
        st.not_ready,
        st.failed,
        st.paused_dropped,
        if n > 0 { (st.not_ready + st.failed) as f64 * 100.0 / n as f64 } else { 0.0 }
    );
    if let Some(m) = &st.fail_msg {
        println!("first failure: {m}");
    }
    println!(
        "audio buffers: system={} mic={} not_ready={} before_first_video={}",
        st.audio_appended, st.mic_appended, st.audio_not_ready, st.audio_early
    );
    println!(
        "START latency ms: shareable_content={:.1} writer_setup={:.1} stream_new+handlers={:.1} start_capture={:.1} start_capture_return->first_append={:.1}",
        ms(t_call, t_content),
        ms(t_content, t_writer),
        ms(t_writer, t_start_call),
        ms(t_start_call, t_started),
        ms(t_started, st.first_append_host_ns)
    );
    println!(
        "START total ms: call->first frame appended={:.1} (excluding shareable_content: {:.1}); first sample callback at {:.1}",
        ms(t_call, st.first_append_host_ns),
        ms(t_content, st.first_append_host_ns),
        ms(t_call, st.first_sample_host_ns)
    );
    println!(
        "STOP latency ms: stop_capture={:.1} finishWriting={:.1} total stop-call->file closed={:.1}",
        ms(t_stop_call, t_stream_stopped),
        ms(t_stream_stopped, t_closed),
        ms(t_stop_call, t_closed)
    );
    println!(
        "CPU: {:.2} cpu-s over {:.2} wall-s = {:.1}% of one core; footprint_mb max={:.1} end={:.1}; rss_mb max={:.1} end={:.1}",
        u1.cpu_s - u0.cpu_s,
        wall,
        (u1.cpu_s - u0.cpu_s) * 100.0 / wall,
        max_fp as f64 / 1048576.0,
        u1.footprint as f64 / 1048576.0,
        max_rss as f64 / 1048576.0,
        u1.rss as f64 / 1048576.0
    );
    if let Some(sh) = &shared {
        let c = &sh.counts;
        println!(
            "input: moves={} buttons={} scrolls={} keys={} flags={} tap_disabled={} cursor_image_changes={} cursor_defs={} cursor_none={} polls={} poll_us avg={:.1} max={:.1}",
            c.moves.load(Ordering::Relaxed),
            c.buttons.load(Ordering::Relaxed),
            c.scrolls.load(Ordering::Relaxed),
            c.keys.load(Ordering::Relaxed),
            c.flags.load(Ordering::Relaxed),
            c.tap_disabled.load(Ordering::Relaxed),
            poller.image_changes,
            poller.defs,
            poller.none_count,
            poller.polls,
            poller.poll_ns_total as f64 / 1e3 / poller.polls.max(1) as f64,
            poller.poll_ns_max as f64 / 1e3
        );
    }
    fin
}
