//! `skew`: clock alignment between input timestamps and video PTS, the
//! showsCursor=false check, and a self-contained exercise of the event tap.
//!
//! A small solid-colour, non-activating panel is put on the main display. A
//! display stream cropped to that panel records with the cursor visible. The
//! cursor is jumped between the panel's left and right halves at known host
//! times; the first frame showing it on the new side gives PTS - jump time.

use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSPanel};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize};
use screencapturekit::cm::SCFrameStatus;
use screencapturekit::prelude::*;

use crate::input;
use crate::record::{arg, pct, pick_display, Args};
use crate::sys::{self, host_ns, ticks_to_ns, CGPoint};

extern "C" {
    fn CGEventCreateScrollWheelEvent2(src: *const c_void, units: u32, count: u32, w1: i32, w2: i32, w3: i32) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(src: *const c_void, keycode: u16, down: bool) -> *mut c_void;
    fn CGEventPostToPid(pid: i32, event: *mut c_void);
    fn CGGetActiveDisplayList(max: u32, out: *mut u32, count: *mut u32) -> i32;
}

objc2::define_class!(
    // A borderless panel refuses key status by default; this one accepts it so
    // a test key event can be routed to our own window and nowhere else.
    #[unsafe(super(NSPanel))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "SpikeKeyPanel"]
    struct KeyPanel;

    impl KeyPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
    }
);

#[derive(Clone, Copy, Debug)]
struct Obs {
    pts_ns: i64,
    display_ns: i64,
    arrive_ns: i64,
    count: u32,
    cx: f64,
}

fn pump(app: &NSApplication, secs: f64) {
    unsafe {
        let until = NSDate::dateWithTimeIntervalSinceNow(secs);
        loop {
            let ev: Option<Retained<AnyObject>> = msg_send![app, nextEventMatchingMask: usize::MAX, untilDate: &*until, inMode: NSDefaultRunLoopMode, dequeue: true];
            match ev {
                Some(e) => {
                    let _: () = msg_send![app, sendEvent: &*e];
                }
                None => break,
            }
        }
    }
}

fn analyse(sb: &CMSampleBuffer) -> Option<(u32, f64)> {
    let pb = sb.pixel_buffer()?;
    let g = pb.lock_read_only().ok()?;
    let (w, h, bpr) = (g.width(), g.height(), g.bytes_per_row());
    let base = g.base_address();
    if base.is_null() {
        return None;
    }
    let px = |x: usize, y: usize| -> [u8; 4] {
        unsafe {
            let p = base.add(y * bpr + x * 4);
            [*p, *p.add(1), *p.add(2), *p.add(3)]
        }
    };
    let bg = px(2, 2);
    let mut count = 0u32;
    let mut sumx = 0u64;
    for y in 0..h {
        for x in 0..w {
            let p = px(x, y);
            let d = (0..3).map(|i| (p[i] as i32 - bg[i] as i32).abs()).max().unwrap();
            if d > 24 {
                count += 1;
                sumx += x as u64;
            }
        }
    }
    Some((count, if count > 0 { sumx as f64 / count as f64 / w as f64 } else { -1.0 }))
}

fn open_stream(
    display: &SCDisplay,
    rect: (f64, f64, f64, f64),
    scale: f64,
    cursor: bool,
    obs: Arc<Mutex<Vec<Obs>>>,
) -> Result<SCStream, String> {
    let filter = SCContentFilter::create()
        .with_display(display)
        .with_excluding_windows(&[])
        .build()
        .map_err(|e| e.to_string())?;
    let cfg = SCStreamConfiguration::new()
        .with_source_rect(CGRect::new(rect.0, rect.1, rect.2, rect.3))
        .with_width((rect.2 * scale) as u32)
        .with_height((rect.3 * scale) as u32)
        .with_pixel_format(PixelFormat::BGRA)
        .with_shows_cursor(cursor)
        .with_fps(120)
        .with_queue_depth(8);
    let mut stream = SCStream::new(&filter, &cfg).map_err(|e| e.to_string())?;
    stream
        .add_output_handler(
            move |sb: CMSampleBuffer, _t: SCStreamOutputType| {
                let arrive = host_ns() as i64;
                if sb.frame_status() != Some(SCFrameStatus::Complete) {
                    return;
                }
                let pts = sb.presentation_timestamp();
                let pts_ns = (pts.value as i128 * 1_000_000_000 / pts.timescale.max(1) as i128) as i64;
                let display_ns = sb.display_time().map(|t| ticks_to_ns(t) as i64).unwrap_or(0);
                if let Some((count, cx)) = analyse(&sb) {
                    obs.lock().unwrap().push(Obs { pts_ns, display_ns, arrive_ns: arrive, count, cx });
                }
            },
            SCStreamOutputType::Screen,
        )
        .map_err(|e| e.to_string())?;
    stream.start_capture().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn stats(name: &str, v: &mut Vec<i64>) {
    if v.is_empty() {
        println!("{name}: no samples");
        return;
    }
    let n = v.len();
    let mean = v.iter().sum::<i64>() as f64 / n as f64 / 1e6;
    println!(
        "{name}: n={n} min={:.2} p50={:.2} mean={mean:.2} p90={:.2} max={:.2} ms",
        pct(v, 0.0) as f64 / 1e6,
        pct(v, 0.5) as f64 / 1e6,
        pct(v, 0.9) as f64 / 1e6,
        pct(v, 1.0) as f64 / 1e6
    );
}

pub fn run(a: &Args) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("not on main thread")?;
    let jumps: usize = arg(a, "jumps", 30);
    let do_click = arg(a, "click", 1) == 1;

    let content = SCShareableContent::get().map_err(|e| e.to_string())?;
    let display = pick_display(&content, "main")?;
    let di = sys::display_info(display.display_id());
    let scale = di.px_w as f64 / di.bounds.size.width;
    println!("main display {}x{} pt, scale {scale}, {} Hz", di.bounds.size.width, di.bounds.size.height, di.hz);

    // Panel rect in CG global coords (top-left origin); main display origin is (0,0).
    let (pw, ph) = (400.0, 200.0);
    let (px0, py0) = (di.bounds.size.width - pw - 60.0, 90.0);
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let ns_rect = NSRect::new(NSPoint::new(px0, di.bounds.size.height - py0 - ph), NSSize::new(pw, ph));
    // borderless (0) | nonactivatingPanel (1<<7): clicking it does not activate this app
    let panel: Retained<KeyPanel> = unsafe {
        let this = mtm.alloc::<KeyPanel>().set_ivars(());
        msg_send![super(this), initWithContentRect: ns_rect, styleMask: (1usize << 7), backing: 2usize, defer: false]
    };
    unsafe {
        let color: Retained<AnyObject> = msg_send![class!(NSColor), colorWithSRGBRed: 1.0f64, green: 0.0f64, blue: 1.0f64, alpha: 1.0f64];
        let _: () = msg_send![&panel, setBackgroundColor: &*color];
        let _: () = msg_send![&panel, setOpaque: true];
        let _: () = msg_send![&panel, setHasShadow: false];
        let _: () = msg_send![&panel, setLevel: 1000isize];
        let _: () = msg_send![&panel, setReleasedWhenClosed: false];
        let _: () = msg_send![&panel, setHidesOnDeactivate: false];
        let _: () = msg_send![&panel, setCollectionBehavior: 1usize]; // canJoinAllSpaces
        let _: () = msg_send![&panel, orderFrontRegardless];
    }
    pump(&app, 0.4);

    let orig = sys::cursor_pos();
    let left = CGPoint { x: px0 + 100.0, y: py0 + 100.0 };
    let right = CGPoint { x: px0 + 300.0, y: py0 + 100.0 };

    // listen-only tap so posted moves come back with their event timestamps
    // optional: also write everything the tap sees to a SOIT track (keycodes redacted)
    let track = match a.get("input") {
        Some(p) => Some(input::Track::create(p).map_err(|e| e.to_string())?),
        None => None,
    };
    let shared = input::Shared::new(track);
    shared.keep_log.store(true, Ordering::Relaxed);
    let tap = input::start_tap(shared.clone(), input::mouse_mask() | input::key_mask());
    println!("event tap created={} (listen preflight={})", tap.created, unsafe { sys::CGPreflightListenEventAccess() });

    let obs = Arc::new(Mutex::new(Vec::<Obs>::new()));
    let stream = open_stream(&display, (px0, py0, pw, ph), scale, true, obs.clone())?;
    unsafe { sys::CGWarpMouseCursorPosition(left) };
    pump(&app, 0.6);

    // ---- A: CGWarpMouseCursorPosition at a known host time
    let mut warps: Vec<(i64, i64, bool)> = Vec::new(); // (before, after, to_right)
    for i in 0..jumps {
        let to_right = i % 2 == 0;
        let t0 = host_ns() as i64;
        unsafe { sys::CGWarpMouseCursorPosition(if to_right { right } else { left }) };
        let t1 = host_ns() as i64;
        warps.push((t0, t1, to_right));
        pump(&app, 0.150 + (i % 7) as f64 * 0.0031);
    }
    // ---- B: posted mouse-moved events, timestamp taken from the tap
    let mut posts: Vec<(i64, bool, CGPoint)> = Vec::new();
    for i in 0..jumps {
        let to_right = i % 2 == 0;
        // distinct y per jump so the tap event can be matched exactly
        let base = if to_right { right } else { left };
        let target = CGPoint { x: base.x, y: base.y + (i as f64) - 15.0 };
        let t0 = host_ns() as i64;
        unsafe {
            let ev = sys::CGEventCreateMouseEvent(std::ptr::null(), sys::EV_MOVED, target, 0);
            sys::CGEventPost(sys::TAP_HID, ev);
            sys::CFRelease(ev);
        }
        posts.push((t0, to_right, target));
        pump(&app, 0.150 + (i % 7) as f64 * 0.0031);
    }
    pump(&app, 0.2);
    let cursor_on = obs.lock().unwrap().clone();

    // ---- C: exercise the tap for button / scroll / key without touching other apps
    let before = (
        shared.counts.buttons.load(Ordering::Relaxed),
        shared.counts.scrolls.load(Ordering::Relaxed),
        shared.counts.keys.load(Ordering::Relaxed),
    );
    if do_click {
        unsafe {
            let _: () = msg_send![&panel, setIgnoresMouseEvents: false];
            pump(&app, 0.05);
            for (ty, _) in [(sys::EV_LDOWN, 0), (sys::EV_LUP, 0)] {
                let ev = sys::CGEventCreateMouseEvent(std::ptr::null(), ty, left, 0);
                sys::CGEventPost(sys::TAP_HID, ev);
                sys::CFRelease(ev);
                pump(&app, 0.03);
            }
            // zero-delta scroll: lands on our own panel
            let ev = CGEventCreateScrollWheelEvent2(std::ptr::null(), 0, 1, 0, 0, 0);
            sys::CGEventPost(sys::TAP_HID, ev);
            sys::CFRelease(ev);
            // key event addressed to this process only (F19): does a session tap see it?
            for down in [true, false] {
                let ev = CGEventCreateKeyboardEvent(std::ptr::null(), 80, down);
                CGEventPostToPid(libc::getpid(), ev);
                sys::CFRelease(ev);
            }
            pump(&app, 0.15);
            let k_pid = shared.counts.keys.load(Ordering::Relaxed) - before.2;
            // Real routing: make our non-activating panel key, and only if it
            // really is key post one F19 down/up through the HID tap.
            let _: () = msg_send![&panel, makeKeyWindow];
            pump(&app, 0.08);
            let is_key: bool = msg_send![&panel, isKeyWindow];
            if is_key {
                for down in [true, false] {
                    let ev = CGEventCreateKeyboardEvent(std::ptr::null(), 80, down);
                    sys::CGEventPost(sys::TAP_HID, ev);
                    sys::CFRelease(ev);
                    pump(&app, 0.03);
                }
            }
            pump(&app, 0.1);
            println!(
                "key test: posted-to-own-pid seen by tap={k_pid}; panel isKeyWindow={is_key}; F19 down/up via HID seen by tap={}",
                shared.counts.keys.load(Ordering::Relaxed) - before.2 - k_pid
            );
            // cursor image change: set a different cursor while over our key panel
            let c_before = input::current_system_cursor().map(|c| c.id).unwrap_or(0);
            let cross: Retained<AnyObject> = msg_send![class!(NSCursor), crosshairCursor];
            let _: () = msg_send![&cross, set];
            pump(&app, 0.12);
            let c_mid = input::current_system_cursor();
            let arrow: Retained<AnyObject> = msg_send![class!(NSCursor), arrowCursor];
            let _: () = msg_send![&arrow, set];
            pump(&app, 0.12);
            let c_after = input::current_system_cursor().map(|c| c.id).unwrap_or(0);
            println!(
                "cursor image change: before={c_before:016x} after [NSCursor crosshair set]={} back to arrow={c_after:016x}",
                c_mid.map(|c| format!("{:016x} hot=({},{}) size=({},{})", c.id, c.hot.0, c.hot.1, c.size.0, c.size.1)).unwrap_or("nil".into())
            );
        }
    }
    let after = (
        shared.counts.buttons.load(Ordering::Relaxed),
        shared.counts.scrolls.load(Ordering::Relaxed),
        shared.counts.keys.load(Ordering::Relaxed),
    );
    println!(
        "tap saw synthetic events: button {} (posted 2 on own panel), scroll {} (posted 1, zero delta), key {} (see key test line)",
        after.0 - before.0,
        after.1 - before.1,
        after.2 - before.2
    );
    let front: bool = unsafe { msg_send![&app, isActive] };
    println!("this process is active after the click + makeKeyWindow steps: {front}");

    // ---- E: cursor image
    let c0 = input::current_system_cursor();
    match &c0 {
        Some(c) => println!("NSCursor.currentSystemCursor: id={:016x} hot=({},{}) size_pt=({},{}) tiff_bytes={}", c.id, c.hot.0, c.hot.1, c.size.0, c.size.1, c.tiff.to_vec().len()),
        None => println!("NSCursor.currentSystemCursor: nil"),
    }

    stream.stop_capture().map_err(|e| e.to_string())?;
    drop(stream);

    // ---- D: showsCursor = false, cursor parked and wiggling inside the rect
    let obs_off = Arc::new(Mutex::new(Vec::<Obs>::new()));
    let stream2 = open_stream(&display, (px0, py0, pw, ph), scale, false, obs_off.clone())?;
    for i in 0..15 {
        unsafe {
            sys::CGWarpMouseCursorPosition(if i % 2 == 0 { left } else { right });
            // change the panel's shade so the stream keeps producing complete
            // frames even though the (hidden) cursor is the only thing moving
            let color: Retained<AnyObject> = msg_send![class!(NSColor), colorWithSRGBRed: 1.0f64, green: 0.0f64, blue: (if i % 2 == 0 { 0.8f64 } else { 1.0f64 }), alpha: 1.0f64];
            let _: () = msg_send![&panel, setBackgroundColor: &*color];
        }
        pump(&app, 0.1);
    }
    stream2.stop_capture().map_err(|e| e.to_string())?;
    drop(stream2);
    let cursor_off = obs_off.lock().unwrap().clone();

    // restore and clean up
    unsafe {
        sys::CGWarpMouseCursorPosition(orig);
        let _: () = msg_send![&panel, orderOut: std::ptr::null::<AnyObject>()];
        let _: () = msg_send![&panel, close];
    }
    pump(&app, 0.05);
    let log = shared.log.lock().unwrap().clone();
    tap.stop();
    shared.flush();

    // ---------------------------------------------------------------- report
    println!("--- clock identity");
    let mut lag: Vec<i64> = cursor_on.iter().map(|o| o.arrive_ns - o.pts_ns).collect();
    stats("callback host time - frame PTS", &mut lag);
    let mut dl: Vec<i64> = cursor_on.iter().filter(|o| o.display_ns != 0).map(|o| o.pts_ns - o.display_ns).collect();
    stats("frame PTS - SCStreamFrameInfo.displayTime", &mut dl);
    let mut tl: Vec<i64> = log.iter().map(|e| e.callback_ns as i64 - e.event_ts_ns as i64).collect();
    stats("tap callback host time - CGEventGetTimestamp", &mut tl);
    if let Some(o) = cursor_on.last() {
        println!("sample: PTS={} ns, host now at callback={} ns (both since boot)", o.pts_ns, o.arrive_ns);
    }

    println!("--- cursor frames (showsCursor=true): {} frames, {} with cursor pixels", cursor_on.len(), cursor_on.iter().filter(|o| o.count > 0).count());
    let first_after = |t: i64, to_right: bool, until: i64| -> Option<&Obs> {
        cursor_on.iter().find(|o| {
            o.pts_ns > t - 30_000_000 && o.pts_ns < until && o.count > 0 && ((o.cx > 0.5) == to_right)
        })
    };
    let mut skew_pts = Vec::new();
    let mut skew_disp = Vec::new();
    let mut unmatched = 0;
    for (i, (t0, t1, to_right)) in warps.iter().enumerate() {
        let until = warps.get(i + 1).map(|w| w.0).unwrap_or(t0 + 150_000_000);
        match first_after(*t0, *to_right, until) {
            Some(o) => {
                let mid = (t0 + t1) / 2;
                skew_pts.push(o.pts_ns - mid);
                if o.display_ns != 0 {
                    skew_disp.push(o.display_ns - mid);
                }
            }
            None => unmatched += 1,
        }
    }
    println!("--- A: CGWarpMouseCursorPosition (host time of the call) vs first frame showing the jump; unmatched={unmatched}");
    println!("per-jump skew ms: {:?}", skew_pts.iter().map(|v| (*v as f64 / 1e5).round() / 10.0).collect::<Vec<_>>());
    stats("frame PTS - warp time", &mut skew_pts);
    stats("frame displayTime - warp time", &mut skew_disp);

    let mut skew_ev = Vec::new();
    let mut skew_ev_disp = Vec::new();
    let mut ev_vs_call = Vec::new();
    let mut unmatched = 0;
    for (i, (t0, to_right, target)) in posts.iter().enumerate() {
        let until = posts.get(i + 1).map(|w| w.0).unwrap_or(t0 + 150_000_000);
        let ev = log.iter().find(|e| e.etype == sys::EV_MOVED && (e.x - target.x).abs() < 0.6 && (e.y - target.y).abs() < 0.6 && (e.event_ts_ns as i64) > t0 - 5_000_000);
        match (ev, first_after(*t0, *to_right, until)) {
            (Some(e), Some(o)) => {
                skew_ev.push(o.pts_ns - e.event_ts_ns as i64);
                if o.display_ns != 0 {
                    skew_ev_disp.push(o.display_ns - e.event_ts_ns as i64);
                }
                ev_vs_call.push(e.event_ts_ns as i64 - t0);
            }
            _ => unmatched += 1,
        }
    }
    println!("--- B: mouse-moved event timestamp (from the listen-only tap) vs first frame showing the move; unmatched={unmatched}");
    println!("per-move skew ms: {:?}", skew_ev.iter().map(|v| (*v as f64 / 1e5).round() / 10.0).collect::<Vec<_>>());
    stats("frame PTS - event timestamp", &mut skew_ev);
    stats("frame displayTime - event timestamp", &mut skew_ev_disp);
    stats("event timestamp - host time just before CGEventPost", &mut ev_vs_call);

    println!("--- D: showsCursor=false");
    let with = cursor_off.iter().filter(|o| o.count > 0).count();
    let maxc = cursor_off.iter().map(|o| o.count).max().unwrap_or(0);
    let on_max = cursor_on.iter().map(|o| o.count).max().unwrap_or(0);
    println!(
        "showsCursor=false: {} complete frames, {} with any non-background pixel, max differing pixels {} (control showsCursor=true: max {} px) => cursor-free: {}",
        cursor_off.len(),
        with,
        maxc,
        on_max,
        !cursor_off.is_empty() && with == 0 && on_max > 0
    );
    std::thread::sleep(Duration::from_millis(50));
    Ok(())
}

#[link(name = "QuartzCore", kind = "framework")]
extern "C" {}

/// `motion`: a non-activating panel with a Core Animation layer that moves on
/// every display refresh (animated by the render server, so the recorder's
/// content changes every frame without this process spending CPU).
pub fn motion(a: &Args) -> Result<(), String> {
    crate::record::install_signals();
    let mtm = MainThreadMarker::new().ok_or("not on main thread")?;
    let secs: f64 = arg(a, "secs", 10.0);
    let which = crate::record::args_s(a, "display", "main");
    // CoreGraphics only: no ScreenCaptureKit use in the motion process
    let mut ids = [0u32; 8];
    let mut n = 0u32;
    unsafe { CGGetActiveDisplayList(8, ids.as_mut_ptr(), &mut n) };
    let main_id = unsafe { sys::CGMainDisplayID() };
    let id = if which == "main" { main_id } else { ids[..n as usize].iter().copied().find(|i| *i != main_id).ok_or("no second display")? };
    let di = sys::display_info(id);
    let main_h = sys::display_info(unsafe { sys::CGMainDisplayID() }).bounds.size.height;
    let (pw, ph) = (arg(a, "w", 900.0f64), arg(a, "h", 500.0f64));
    let (cx, cy) = (di.bounds.origin.x + 80.0, di.bounds.origin.y + 120.0);
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let ns_rect = NSRect::new(NSPoint::new(cx, main_h - cy - ph), NSSize::new(pw, ph));
    unsafe {
        let panel: Retained<NSPanel> = msg_send![mtm.alloc::<NSPanel>(), initWithContentRect: ns_rect, styleMask: (1usize << 7), backing: 2usize, defer: false];
        let bg: Retained<AnyObject> = msg_send![class!(NSColor), colorWithSRGBRed: 0.1f64, green: 0.1f64, blue: 0.12f64, alpha: 1.0f64];
        let _: () = msg_send![&panel, setBackgroundColor: &*bg];
        let _: () = msg_send![&panel, setLevel: arg(a, "level", 1000isize)];
        let _: () = msg_send![&panel, setReleasedWhenClosed: false];
        let _: () = msg_send![&panel, setHidesOnDeactivate: false];
        let _: () = msg_send![&panel, setIgnoresMouseEvents: true];
        let view: Retained<AnyObject> = msg_send![&panel, contentView];
        let _: () = msg_send![&view, setWantsLayer: true];
        let root: Retained<AnyObject> = msg_send![&view, layer];
        for i in 0..6 {
            let layer: Retained<AnyObject> = msg_send![class!(CALayer), layer];
            let col: Retained<AnyObject> = msg_send![class!(NSColor), colorWithSRGBRed: 0.2 + 0.13 * i as f64, green: 0.9 - 0.12 * i as f64, blue: 0.4f64, alpha: 1.0f64];
            let cg: *const c_void = msg_send![&col, CGColor];
            let _: () = msg_send![&layer, setBackgroundColor: cg];
            let frame = NSRect::new(NSPoint::new(0.0, 20.0 + 78.0 * i as f64), NSSize::new(120.0, 60.0));
            let _: () = msg_send![&layer, setFrame: frame];
            let _: () = msg_send![&root, addSublayer: &*layer];
            let key = objc2_foundation::NSString::from_str("position.x");
            let anim: Retained<AnyObject> = msg_send![class!(CABasicAnimation), animationWithKeyPath: &*key];
            let from = objc2_foundation::NSNumber::new_f64(60.0);
            let to = objc2_foundation::NSNumber::new_f64(pw - 60.0);
            let _: () = msg_send![&anim, setFromValue: &*from];
            let _: () = msg_send![&anim, setToValue: &*to];
            let _: () = msg_send![&anim, setDuration: 0.7f64 + 0.23 * i as f64];
            let _: () = msg_send![&anim, setAutoreverses: true];
            let _: () = msg_send![&anim, setRepeatCount: f32::INFINITY];
            let k2 = objc2_foundation::NSString::from_str("move");
            let _: () = msg_send![&layer, addAnimation: &*anim, forKey: &*k2];
        }
        let _: () = msg_send![&panel, orderFrontRegardless];
        println!("motion panel on display {} at ({cx},{cy}) {pw}x{ph} for {secs}s", di.id);
        let t0 = std::time::Instant::now();
        while t0.elapsed().as_secs_f64() < secs && !crate::record::STOP.load(Ordering::SeqCst) {
            pump(&app, 0.1);
        }
        let _: () = msg_send![&panel, orderOut: std::ptr::null::<AnyObject>()];
        let _: () = msg_send![&panel, close];
        pump(&app, 0.05);
    }
    Ok(())
}
