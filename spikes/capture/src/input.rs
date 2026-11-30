//! Input track: listen-only CGEventTap for buttons / scroll / keys / moves,
//! plus main-thread polling of the system cursor image. Everything is stamped
//! in host-time nanoseconds (the same clock as SCK sample-buffer PTS).
//!
//! On-disk format "SOIT" v1 (little endian, append-only):
//!   header  : "SOIT" u16 version u16 header_len(=32) u64 t0_host_ns
//!             u32 mach_numer u32 mach_denom u64 wallclock_unix_ms
//!   record  : u32 body_len | u8 kind | u64 t_host_ns | payload   (body = kind+t+payload)
//! A reader stops at the first record whose body is cut short, so a crash
//! costs at most the records since the last flush.
#![allow(dead_code)]

use std::collections::HashSet;
use std::ffi::c_void;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSData, NSPoint, NSSize};

use crate::sys::*;

pub const K_MOVE: u8 = 1; // f32 x, f32 y                      (global display points, top-left origin)
pub const K_BUTTON: u8 = 2; // u8 button, u8 down, u8 clicks, f32 x, f32 y
pub const K_SCROLL: u8 = 3; // f32 dx, f32 dy, u8 continuous, f32 x, f32 y
pub const K_KEY: u8 = 4; // u16 keycode, u8 down, u8 repeat, u32 flags
pub const K_FLAGS: u8 = 5; // u32 flags
pub const K_CURSOR: u8 = 6; // u64 cursor_id                    (image now showing)
pub const K_CURSOR_DEF: u8 = 7; // u64 cursor_id, f32 hot_x, f32 hot_y, f32 w_pt, f32 h_pt, u32 png_len, png
pub const K_VIDEO_START: u8 = 8; // u64 first_video_pts_host_ns      (file time 0)
pub const K_MARK: u8 = 9; // u8 len, utf8                      (pause/resume/marker)
pub const KEYCODE_REDACTED: u16 = 0xFFFF;

pub struct Track {
    w: BufWriter<File>,
    pub records: u64,
}

impl Track {
    pub fn create(path: &str) -> std::io::Result<Self> {
        let mut w = BufWriter::new(File::create(path)?);
        let tb = timebase();
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        w.write_all(b"SOIT")?;
        w.write_all(&1u16.to_le_bytes())?;
        w.write_all(&32u16.to_le_bytes())?;
        w.write_all(&host_ns().to_le_bytes())?;
        w.write_all(&tb.numer.to_le_bytes())?;
        w.write_all(&tb.denom.to_le_bytes())?;
        w.write_all(&unix_ms.to_le_bytes())?;
        w.flush()?;
        Ok(Self { w, records: 0 })
    }
    pub fn rec(&mut self, kind: u8, t_ns: u64, payload: &[u8]) {
        let len = (1 + 8 + payload.len()) as u32;
        let _ = self.w.write_all(&len.to_le_bytes());
        let _ = self.w.write_all(&[kind]);
        let _ = self.w.write_all(&t_ns.to_le_bytes());
        let _ = self.w.write_all(payload);
        self.records += 1;
    }
    pub fn flush(&mut self) {
        let _ = self.w.flush();
    }
}

#[derive(Default)]
pub struct Counts {
    pub moves: AtomicU64,
    pub buttons: AtomicU64,
    pub scrolls: AtomicU64,
    pub keys: AtomicU64,
    pub flags: AtomicU64,
    pub tap_disabled: AtomicU64,
}

/// One raw tap observation, kept in memory for the clock tests.
#[derive(Clone, Copy, Debug)]
pub struct TapEvent {
    pub etype: u32,
    pub event_ts_ns: u64,
    pub callback_ns: u64,
    pub x: f64,
    pub y: f64,
}

pub struct Shared {
    pub track: Mutex<Option<Track>>,
    pub counts: Counts,
    pub log: Mutex<Vec<TapEvent>>,
    pub keep_log: AtomicBool,
    pub record_keycodes: AtomicBool,
}

impl Shared {
    pub fn new(track: Option<Track>) -> Arc<Self> {
        Arc::new(Self {
            track: Mutex::new(track),
            counts: Counts::default(),
            log: Mutex::new(Vec::new()),
            keep_log: AtomicBool::new(false),
            record_keycodes: AtomicBool::new(false),
        })
    }
    pub fn rec(&self, kind: u8, t: u64, payload: &[u8]) {
        if let Some(tr) = self.track.lock().unwrap().as_mut() {
            tr.rec(kind, t, payload);
        }
    }
    pub fn flush(&self) {
        if let Some(tr) = self.track.lock().unwrap().as_mut() {
            tr.flush();
        }
    }
}

extern "C" fn tap_cb(_p: *mut c_void, etype: u32, ev: *mut c_void, refcon: *mut c_void) -> *mut c_void {
    let sh = unsafe { &*(refcon as *const Shared) };
    if etype == EV_TAP_DISABLED_TIMEOUT || etype == EV_TAP_DISABLED_USER {
        sh.counts.tap_disabled.fetch_add(1, Ordering::Relaxed);
        return ev;
    }
    let now = host_ns();
    // CGEventGetTimestamp is documented as nanoseconds since startup: host time.
    let ts = unsafe { CGEventGetTimestamp(ev) };
    let loc = unsafe { CGEventGetLocation(ev) };
    if sh.keep_log.load(Ordering::Relaxed) {
        sh.log.lock().unwrap().push(TapEvent { etype, event_ts_ns: ts, callback_ns: now, x: loc.x, y: loc.y });
    }
    let xy = |v: &mut Vec<u8>| {
        v.extend_from_slice(&(loc.x as f32).to_le_bytes());
        v.extend_from_slice(&(loc.y as f32).to_le_bytes());
    };
    let mut p = Vec::with_capacity(16);
    match etype {
        EV_MOVED | EV_LDRAG | EV_RDRAG | EV_ODRAG => {
            sh.counts.moves.fetch_add(1, Ordering::Relaxed);
            xy(&mut p);
            sh.rec(K_MOVE, ts, &p);
        }
        EV_LDOWN | EV_LUP | EV_RDOWN | EV_RUP | EV_ODOWN | EV_OUP => {
            sh.counts.buttons.fetch_add(1, Ordering::Relaxed);
            let button = unsafe { CGEventGetIntegerValueField(ev, F_BUTTON) } as u8;
            let clicks = unsafe { CGEventGetIntegerValueField(ev, F_CLICK_STATE) } as u8;
            let down = matches!(etype, EV_LDOWN | EV_RDOWN | EV_ODOWN) as u8;
            p.extend_from_slice(&[button, down, clicks]);
            xy(&mut p);
            sh.rec(K_BUTTON, ts, &p);
        }
        EV_SCROLL => {
            sh.counts.scrolls.fetch_add(1, Ordering::Relaxed);
            let dy = unsafe { CGEventGetDoubleValueField(ev, F_SCROLL_POINT_Y) } as f32;
            let dx = unsafe { CGEventGetDoubleValueField(ev, F_SCROLL_POINT_X) } as f32;
            let cont = unsafe { CGEventGetIntegerValueField(ev, F_SCROLL_CONTINUOUS) } as u8;
            p.extend_from_slice(&dx.to_le_bytes());
            p.extend_from_slice(&dy.to_le_bytes());
            p.push(cont);
            xy(&mut p);
            sh.rec(K_SCROLL, ts, &p);
        }
        EV_KEYDOWN | EV_KEYUP => {
            sh.counts.keys.fetch_add(1, Ordering::Relaxed);
            // The spike never stores which key by default: other people are
            // typing on this machine while it runs.
            let code = if sh.record_keycodes.load(Ordering::Relaxed) {
                unsafe { CGEventGetIntegerValueField(ev, F_KEYCODE) as u16 }
            } else {
                KEYCODE_REDACTED
            };
            let rep = unsafe { CGEventGetIntegerValueField(ev, F_AUTOREPEAT) } as u8;
            let flags = unsafe { CGEventGetFlags(ev) } as u32;
            p.extend_from_slice(&code.to_le_bytes());
            p.push((etype == EV_KEYDOWN) as u8);
            p.push(rep);
            p.extend_from_slice(&flags.to_le_bytes());
            sh.rec(K_KEY, ts, &p);
        }
        EV_FLAGS => {
            sh.counts.flags.fetch_add(1, Ordering::Relaxed);
            let flags = unsafe { CGEventGetFlags(ev) } as u32;
            p.extend_from_slice(&flags.to_le_bytes());
            sh.rec(K_FLAGS, ts, &p);
        }
        _ => {}
    }
    ev
}

fn mask(types: &[u32]) -> u64 {
    types.iter().fold(0u64, |m, t| m | (1u64 << t))
}
pub fn mouse_mask() -> u64 {
    mask(&[EV_LDOWN, EV_LUP, EV_RDOWN, EV_RUP, EV_MOVED, EV_LDRAG, EV_RDRAG, EV_SCROLL, EV_ODOWN, EV_OUP, EV_ODRAG])
}
pub fn key_mask() -> u64 {
    mask(&[EV_KEYDOWN, EV_KEYUP, EV_FLAGS])
}

/// Result of trying to create a listen-only tap.
pub struct TapHandle {
    pub created: bool,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl TapHandle {
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Starts a listen-only session tap on its own thread with its own run loop.
pub fn start_tap(shared: Arc<Shared>, events: u64) -> TapHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    let join = std::thread::Builder::new()
        .name("input-tap".into())
        .spawn(move || unsafe {
            let refcon = Arc::as_ptr(&shared) as *mut c_void;
            // tap = session, place = head insert (0), options = listen only (1)
            let port = CGEventTapCreate(TAP_SESSION, 0, 1, events, tap_cb, refcon);
            if port.is_null() {
                let _ = tx.send(false);
                return;
            }
            let src = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
            CFRunLoopAddSource(CFRunLoopGetCurrent(), src, kCFRunLoopCommonModes);
            CGEventTapEnable(port, true);
            let _ = tx.send(true);
            while !stop2.load(Ordering::Relaxed) {
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, 0);
            }
            CGEventTapEnable(port, false);
            CFRelease(src);
            CFRelease(port);
            drop(shared);
        })
        .ok();
    let created = rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or(false);
    TapHandle { created, stop, join }
}

// ---------------------------------------------------------------- cursor image

pub struct CursorSnap {
    pub id: u64,
    pub hot: (f64, f64),
    pub size: (f64, f64),
    pub tiff: Retained<NSData>,
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// `NSCursor.currentSystemCursor`: the cursor the window server is showing,
/// whichever app set it. Public API, no permission.
pub fn current_system_cursor() -> Option<CursorSnap> {
    unsafe {
        let c: Option<Retained<AnyObject>> = msg_send![class!(NSCursor), currentSystemCursor];
        let c = c?;
        let img: Option<Retained<AnyObject>> = msg_send![&c, image];
        let img = img?;
        let hot: NSPoint = msg_send![&c, hotSpot];
        let size: NSSize = msg_send![&img, size];
        let tiff: Option<Retained<NSData>> = msg_send![&img, TIFFRepresentation];
        let tiff = tiff?;
        let id = fnv(&tiff.to_vec()) ^ ((hot.x as u64) << 48) ^ ((hot.y as u64) << 56);
        Some(CursorSnap { id, hot: (hot.x, hot.y), size: (size.width, size.height), tiff })
    }
}

pub fn tiff_to_png(tiff: &NSData) -> Option<Vec<u8>> {
    unsafe {
        let rep: Option<Retained<AnyObject>> = msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
        let rep = rep?;
        let props: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
        // NSBitmapImageFileTypePNG = 4
        let png: Option<Retained<NSData>> = msg_send![&rep, representationUsingType: 4usize, properties: &*props];
        Some(png?.to_vec())
    }
}

/// Polls cursor position and image; call from the main thread at ~60 Hz.
pub struct CursorPoller {
    last_id: u64,
    last_pos: CGPoint,
    seen: HashSet<u64>,
    pub image_changes: u64,
    pub defs: u64,
    pub polls: u64,
    pub poll_ns_total: u64,
    pub poll_ns_max: u64,
    pub none_count: u64,
    tick_no: u64,
    pub log: Vec<(u64, u64, (f64, f64), (f64, f64))>,
}

impl CursorPoller {
    pub fn new() -> Self {
        Self {
            last_id: 0,
            last_pos: CGPoint { x: -1e9, y: -1e9 },
            seen: HashSet::new(),
            image_changes: 0,
            defs: 0,
            polls: 0,
            poll_ns_total: 0,
            poll_ns_max: 0,
            none_count: 0,
            tick_no: 0,
            log: Vec::new(),
        }
    }

    /// `poll_position`: also write K_MOVE from polling (used when no tap exists).
    pub fn tick(&mut self, sh: &Shared, poll_position: bool) {
        let t0 = host_ns();
        if poll_position {
            let p = cursor_pos();
            if p != self.last_pos {
                self.last_pos = p;
                let mut b = Vec::with_capacity(8);
                b.extend_from_slice(&(p.x as f32).to_le_bytes());
                b.extend_from_slice(&(p.y as f32).to_le_bytes());
                sh.rec(K_MOVE, t0, &b);
            }
        }
        // Cursor image: every other tick (~30 Hz), cheap fingerprint first; the
        // PNG is only produced the first time an image is seen.
        self.tick_no += 1;
        if self.tick_no % 2 == 0 {
            objc2::rc::autoreleasepool(|_| match cursor_fingerprint() {
                None => self.none_count += 1,
                Some((id, hot, size, _px)) => {
                    if id != self.last_id {
                        self.last_id = id;
                        self.image_changes += 1;
                        self.log.push((t0, id, hot, size));
                        if self.seen.insert(id) {
                            if let Some(png) = current_system_cursor().and_then(|c| tiff_to_png(&c.tiff)) {
                                let mut b = Vec::with_capacity(28 + png.len());
                                b.extend_from_slice(&id.to_le_bytes());
                                b.extend_from_slice(&(hot.0 as f32).to_le_bytes());
                                b.extend_from_slice(&(hot.1 as f32).to_le_bytes());
                                b.extend_from_slice(&(size.0 as f32).to_le_bytes());
                                b.extend_from_slice(&(size.1 as f32).to_le_bytes());
                                b.extend_from_slice(&(png.len() as u32).to_le_bytes());
                                b.extend_from_slice(&png);
                                sh.rec(K_CURSOR_DEF, t0, &b);
                                self.defs += 1;
                            }
                        }
                        sh.rec(K_CURSOR, t0, &id.to_le_bytes());
                    }
                }
            });
        }
        let dt = host_ns() - t0;
        self.polls += 1;
        self.poll_ns_total += dt;
        self.poll_ns_max = self.poll_ns_max.max(dt);
    }
}

// ---------------------------------------------------------------- reader

fn f32at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Reads a SOIT file and prints it as JSON Lines. Returns (records, trailing bytes ignored).
pub fn dump(path: &str, out: &mut dyn Write, pngs_dir: Option<&str>) -> std::io::Result<(u64, usize)> {
    let mut buf = Vec::new();
    File::open(path)?.read_to_end(&mut buf)?;
    if buf.len() < 32 || &buf[0..4] != b"SOIT" {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "not a SOIT file"));
    }
    let ver = u16::from_le_bytes(buf[4..6].try_into().unwrap());
    let hlen = u16::from_le_bytes(buf[6..8].try_into().unwrap()) as usize;
    let t0 = u64::from_le_bytes(buf[8..16].try_into().unwrap());
    let numer = u32::from_le_bytes(buf[16..20].try_into().unwrap());
    let denom = u32::from_le_bytes(buf[20..24].try_into().unwrap());
    let unix_ms = u64::from_le_bytes(buf[24..32].try_into().unwrap());
    writeln!(out, "{{\"soit\":{ver},\"t0_host_ns\":{t0},\"mach_timebase\":[{numer},{denom}],\"unix_ms\":{unix_ms}}}")?;
    let mut o = hlen;
    let mut n = 0u64;
    while o + 4 <= buf.len() {
        let len = u32::from_le_bytes(buf[o..o + 4].try_into().unwrap()) as usize;
        if len < 9 || o + 4 + len > buf.len() {
            break; // truncated tail: stop, keep what we have
        }
        let b = &buf[o + 4..o + 4 + len];
        let kind = b[0];
        let t = u64::from_le_bytes(b[1..9].try_into().unwrap());
        let p = &b[9..];
        let rel = (t as i128 - t0 as i128) as f64 / 1e6;
        let head = format!("{{\"t_ns\":{t},\"ms\":{rel:.3},");
        match kind {
            K_MOVE => writeln!(out, "{head}\"k\":\"move\",\"x\":{:.1},\"y\":{:.1}}}", f32at(p, 0), f32at(p, 4))?,
            K_BUTTON => writeln!(out, "{head}\"k\":\"button\",\"button\":{},\"down\":{},\"clicks\":{},\"x\":{:.1},\"y\":{:.1}}}", p[0], p[1] == 1, p[2], f32at(p, 3), f32at(p, 7))?,
            K_SCROLL => writeln!(out, "{head}\"k\":\"scroll\",\"dx\":{:.2},\"dy\":{:.2},\"continuous\":{},\"x\":{:.1},\"y\":{:.1}}}", f32at(p, 0), f32at(p, 4), p[8] == 1, f32at(p, 9), f32at(p, 13))?,
            K_KEY => {
                let code = u16::from_le_bytes(p[0..2].try_into().unwrap());
                let flags = u32::from_le_bytes(p[4..8].try_into().unwrap());
                let code_s = if code == KEYCODE_REDACTED { "null".to_string() } else { code.to_string() };
                writeln!(out, "{head}\"k\":\"key\",\"keycode\":{code_s},\"down\":{},\"repeat\":{},\"flags\":{flags}}}", p[2] == 1, p[3] == 1)?
            }
            K_FLAGS => writeln!(out, "{head}\"k\":\"flags\",\"flags\":{}}}", u32::from_le_bytes(p[0..4].try_into().unwrap()))?,
            K_CURSOR => writeln!(out, "{head}\"k\":\"cursor\",\"id\":\"{:016x}\"}}", u64::from_le_bytes(p[0..8].try_into().unwrap()))?,
            K_CURSOR_DEF => {
                let id = u64::from_le_bytes(p[0..8].try_into().unwrap());
                let plen = u32::from_le_bytes(p[24..28].try_into().unwrap()) as usize;
                if let Some(d) = pngs_dir {
                    let _ = std::fs::write(format!("{d}/cursor_{id:016x}.png"), &p[28..28 + plen]);
                }
                writeln!(out, "{head}\"k\":\"cursor_def\",\"id\":\"{id:016x}\",\"hot\":[{:.1},{:.1}],\"size_pt\":[{:.1},{:.1}],\"png_bytes\":{plen}}}", f32at(p, 8), f32at(p, 12), f32at(p, 16), f32at(p, 20))?
            }
            K_VIDEO_START => writeln!(out, "{head}\"k\":\"video_start\",\"first_pts_host_ns\":{}}}", u64::from_le_bytes(p[0..8].try_into().unwrap()))?,
            K_MARK => writeln!(out, "{head}\"k\":\"mark\",\"name\":\"{}\"}}", String::from_utf8_lossy(&p[1..1 + p[0] as usize]))?,
            other => writeln!(out, "{head}\"k\":\"unknown\",\"kind\":{other},\"len\":{}}}", p.len())?,
        }
        n += 1;
        o += 4 + len;
    }
    Ok((n, buf.len() - o))
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGImageGetDataProvider(img: *const c_void) -> *const c_void;
    fn CGDataProviderCopyData(p: *const c_void) -> *const c_void;
    fn CGImageGetWidth(img: *const c_void) -> usize;
    fn CGImageGetHeight(img: *const c_void) -> usize;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDataGetLength(d: *const c_void) -> isize;
    fn CFDataGetBytePtr(d: *const c_void) -> *const u8;
}

/// Cheap fingerprint of the current system cursor: hot spot, size and a hash
/// of the backing CGImage bytes (no TIFF encode).
pub fn cursor_fingerprint() -> Option<(u64, (f64, f64), (f64, f64), (usize, usize))> {
    unsafe {
        let c: Option<Retained<AnyObject>> = msg_send![class!(NSCursor), currentSystemCursor];
        let c = c?;
        let img: Option<Retained<AnyObject>> = msg_send![&c, image];
        let img = img?;
        let hot: NSPoint = msg_send![&c, hotSpot];
        let size: NSSize = msg_send![&img, size];
        let cg: *const c_void = msg_send![&img, CGImageForProposedRect: std::ptr::null_mut::<c_void>(), context: std::ptr::null::<AnyObject>(), hints: std::ptr::null::<AnyObject>()];
        if cg.is_null() {
            return None;
        }
        let data = CGDataProviderCopyData(CGImageGetDataProvider(cg));
        if data.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(CFDataGetBytePtr(data), CFDataGetLength(data) as usize);
        let h = fnv(bytes) ^ ((hot.x as u64) << 48) ^ ((hot.y as u64) << 56);
        let px = (CGImageGetWidth(cg), CGImageGetHeight(cg));
        CFRelease(data);
        Some((h, (hot.x, hot.y), (size.width, size.height), px))
    }
}

pub fn bench_cursor() {
    let n = 200;
    let time = |name: &str, f: &dyn Fn()| {
        let t0 = host_ns();
        for _ in 0..n {
            objc2::rc::autoreleasepool(|_| f());
        }
        println!("{name}: {:.1} us per call", (host_ns() - t0) as f64 / 1e3 / n as f64);
    };
    time("NSCursor.currentSystemCursor only", &|| unsafe {
        let _c: Option<Retained<AnyObject>> = msg_send![class!(NSCursor), currentSystemCursor];
    });
    time("+ image, hotSpot, size, CGImage bytes hash (cursor_fingerprint)", &|| {
        let _ = cursor_fingerprint();
    });
    time("+ TIFFRepresentation hash (current_system_cursor)", &|| {
        let _ = current_system_cursor();
    });
    println!("fingerprint: {:?}", cursor_fingerprint().map(|f| (format!("{:016x}", f.0), f.1, f.2, f.3)));
    let u = usage();
    println!("footprint after bench: {:.1} MB", u.footprint as f64 / 1048576.0);
}
