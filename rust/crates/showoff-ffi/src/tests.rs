use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;
use std::time::Duration;

use showoff_core::RetainedSurface;

use super::*;

/// One temp data root for every test in this process, given to the core
/// through `so_core_init` before anything attaches.
fn init() -> &'static std::path::Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    let config = serde_json::json!({"data_dir": dir.path()}).to_string();
    // SAFETY: a readable buffer of the given length.
    let code = unsafe { so_core_init(config.as_ptr(), config.len()) };
    assert_eq!(code, status::OK, "{:?}", last_error());
    dir.path()
}

fn last_error() -> Option<String> {
    let message = so_last_error();
    if message.is_null() {
        return None;
    }
    // SAFETY: just returned by `so_last_error`.
    let text = unsafe { std::ffi::CStr::from_ptr(message) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: as above, and not yet freed.
    unsafe { so_free_string(message) };
    Some(text)
}

unsafe extern "C" fn collect(ctx: *mut c_void, bytes: *const u8, len: usize) {
    // SAFETY: the test passes a leaked `mpsc::Sender` as `ctx`.
    let tx = unsafe { &*(ctx as *const mpsc::Sender<Vec<u8>>) };
    // SAFETY: the core guarantees `len` readable bytes for the call.
    let _ = tx.send(unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec());
}

/// Attach a collecting callback sink.
fn attach_collector() -> (u32, mpsc::Receiver<Vec<u8>>) {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let ctx = Box::into_raw(Box::new(tx)) as *mut c_void;
    let mut sink = 0u32;
    // SAFETY: valid callback, leaked context, writable out pointer.
    let code = unsafe { so_attach_callback(Some(collect), ctx, &mut sink) };
    assert_eq!(code, status::OK);
    (sink, rx)
}

fn call(sink: u32, request_id: u64, op: showoff_types::Op, payload: &str) {
    // SAFETY: a readable buffer of the given length.
    let code = unsafe { so_call(sink, request_id, op as u32, payload.as_ptr(), payload.len()) };
    assert_eq!(code, status::OK);
}

/// The next envelope that satisfies `want`, skipping others (events from
/// tests running in parallel reach every sink).
fn next_matching(rx: &mpsc::Receiver<Vec<u8>>, want: impl Fn(&str) -> bool) -> String {
    loop {
        let bytes = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        if want(&text) {
            return text;
        }
    }
}

#[test]
fn a_callback_sink_gets_the_ping_response() {
    init();
    let (sink, rx) = attach_collector();
    // SAFETY: null payload with zero length is allowed.
    assert_eq!(
        unsafe { so_call(sink, 42, 1, std::ptr::null(), 0) },
        status::OK
    );
    let text = next_matching(&rx, |t| t.starts_with(r#"{"k":"res""#));
    assert!(
        text.starts_with(r#"{"k":"res","id":42,"ok":{"#) && text.contains(r#""abi":7"#),
        "{text}"
    );
    assert_eq!(so_abi_version(), 7);
    assert_eq!(so_detach(sink), status::OK);
    assert_eq!(so_detach(sink), status::INVALID_SINK);
    assert!(last_error().is_some());
}

#[test]
fn core_init_is_idempotent_and_refuses_another_data_dir() {
    let dir = init();
    assert_eq!(init(), dir);
    // No config, an empty object and null all mean "no opinion".
    // SAFETY: null with zero length is allowed.
    assert_eq!(unsafe { so_core_init(std::ptr::null(), 0) }, status::OK);
    for config in ["{}", "null", r#"{"data_dir":""}"#] {
        // SAFETY: a readable buffer of the given length.
        let code = unsafe { so_core_init(config.as_ptr(), config.len()) };
        assert_eq!(code, status::OK, "{config}");
    }
    for config in ["{", "[]", r#"{"data_dir":7}"#] {
        // SAFETY: a readable buffer of the given length.
        let code = unsafe { so_core_init(config.as_ptr(), config.len()) };
        assert_eq!(code, status::INVALID_ARGUMENT, "{config}");
    }
    // SAFETY: null with a non-zero length is refused before any read.
    assert_eq!(
        unsafe { so_core_init(std::ptr::null(), 4) },
        status::INVALID_ARGUMENT
    );

    let other = tempfile::tempdir().unwrap();
    let config = serde_json::json!({"data_dir": other.path()}).to_string();
    // SAFETY: a readable buffer of the given length.
    let code = unsafe { so_core_init(config.as_ptr(), config.len()) };
    // With `SHOWOFF_DATA_DIR` set, every request resolves to it and agrees.
    if std::env::var_os(showoff_core::DATA_DIR_ENV).is_none() {
        assert_eq!(code, status::ALREADY_INITIALISED);
        assert!(last_error().unwrap().contains("already running"));
    } else {
        assert_eq!(code, status::OK);
    }
}

#[test]
fn info_reports_the_data_dir_given_at_init() {
    let dir = init();
    let (sink, rx) = attach_collector();
    call(sink, 7, showoff_types::Op::CoreInfo, "null");
    let text = next_matching(&rx, |t| t.starts_with(r#"{"k":"res","id":7,"#));
    let envelope: serde_json::Value = serde_json::from_str(&text).unwrap();
    if std::env::var_os(showoff_core::DATA_DIR_ENV).is_none() {
        assert_eq!(
            envelope["ok"]["data_dir"]
                .as_str()
                .map(std::path::Path::new),
            Some(dir)
        );
    }
    assert_eq!(so_detach(sink), status::OK);
}

#[test]
fn a_ui_request_reaches_every_sink_as_an_event() {
    init();
    let (asking, asking_rx) = attach_collector();
    let (listening, listening_rx) = attach_collector();
    call(
        asking,
        5,
        showoff_types::Op::UiRequest,
        r#"{"action":"overlay.open","args":{"mode":"region"}}"#,
    );
    let event =
        r#"{"k":"evt","t":"ui.requested","v":{"action":"overlay.open","args":{"mode":"region"}}}"#;
    assert_eq!(next_matching(&listening_rx, |t| t == event), event);
    // The asker gets both, in either order.
    let response = r#"{"k":"res","id":5,"ok":{}}"#;
    let mut got = [
        next_matching(&asking_rx, |t| t == event || t == response),
        next_matching(&asking_rx, |t| t == event || t == response),
    ];
    got.sort();
    assert_eq!(got, [event, response]);
    assert_eq!(so_detach(asking), status::OK);
    assert_eq!(so_detach(listening), status::OK);
}

#[test]
fn a_failed_op_is_an_error_response() {
    init();
    let (sink, rx) = attach_collector();
    call(sink, 11, showoff_types::Op::LibraryGet, r#"{"id":"nope"}"#);
    let text = next_matching(&rx, |t| t.starts_with(r#"{"k":"res","id":11,"#));
    assert!(text.contains(r#""err":{"code":"not_found""#), "{text}");
    call(
        sink,
        12,
        showoff_types::Op::LibraryList,
        r#"{"limit":5,"offset":0}"#,
    );
    let text = next_matching(&rx, |t| t.starts_with(r#"{"k":"res","id":12,"#));
    assert!(text.contains(r#""ok":{"items":["#), "{text}");
    assert_eq!(so_detach(sink), status::OK);
}

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceGetWidth(surface: *mut c_void) -> usize;
    fn IOSurfaceGetHeight(surface: *mut c_void) -> usize;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *mut c_void);
    fn CFGetRetainCount(object: *mut c_void) -> isize;
}

/// Needs the screen and the Screen Recording grant, so it runs on purpose:
/// `cargo test -p showoff-ffi -- --ignored`.
#[test]
#[ignore = "captures the screen"]
fn a_real_snapshot_token_gives_an_iosurface_once() {
    init();
    let (sink, rx) = attach_collector();
    call(sink, 20, showoff_types::Op::CaptureContent, "null");
    let text = next_matching(&rx, |t| t.starts_with(r#"{"k":"res","id":20,"#));
    let content: serde_json::Value = serde_json::from_str(&text).unwrap();
    let display = &content["ok"]["displays"][0];
    let id = display["id"].as_u64().expect(&text);

    call(
        sink,
        21,
        showoff_types::Op::CaptureSnapshot,
        &format!(r#"{{"display":{id}}}"#),
    );
    let text = next_matching(&rx, |t| t.starts_with(r#"{"k":"res","id":21,"#));
    let reply: serde_json::Value = serde_json::from_str(&text).unwrap();
    let token = reply["ok"]["surface_token"].as_u64().expect(&text);
    let width = reply["ok"]["width_px"].as_u64().unwrap() as usize;
    let height = reply["ok"]["height_px"].as_u64().unwrap() as usize;
    let scale = display["scale"].as_f64().unwrap();
    assert_eq!(
        width,
        (display["frame"]["w"].as_f64().unwrap() * scale).round() as usize
    );

    let surface = so_surface_take(token);
    assert!(!surface.is_null());
    // SAFETY: a live IOSurfaceRef we own one retain of.
    unsafe {
        assert_eq!(IOSurfaceGetWidth(surface), width);
        assert_eq!(IOSurfaceGetHeight(surface), height);
        // The table gave up its retain; ours is the only one left.
        assert_eq!(CFGetRetainCount(surface), 1);
        CFRelease(surface);
    }
    assert!(so_surface_take(token).is_null());
    println!("snapshot of display {id}: {width}x{height} px, token {token}");
    assert_eq!(so_detach(sink), status::OK);
}

#[test]
fn a_call_on_an_unknown_sink_is_refused() {
    // SAFETY: null payload with zero length is allowed.
    assert_eq!(
        unsafe { so_call(9_999, 1, 1, std::ptr::null(), 0) },
        status::INVALID_SINK
    );
    assert_eq!(so_detach(9_999), status::INVALID_SINK);
}

#[test]
fn a_dart_port_needs_init_first() {
    let mut sink = 0u32;
    // SAFETY: writable out pointer.
    let code = unsafe { so_attach_dart_port(1, &mut sink) };
    assert_eq!(code, status::NOT_INITIALISED);
}

struct FakeSurface(Arc<AtomicUsize>);

impl RetainedSurface for FakeSurface {
    fn into_raw(self: Box<Self>) -> *mut c_void {
        0xBEEF_usize as *mut c_void
    }
}

impl Drop for FakeSurface {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn a_surface_token_is_redeemed_once() {
    init();
    assert!(so_surface_take(0).is_null());
    assert!(so_surface_take(u64::MAX).is_null());
    let dropped = Arc::new(AtomicUsize::new(0));
    let core = &running().unwrap().core;
    let token = core
        .surfaces()
        .insert(Box::new(FakeSurface(dropped.clone())));
    assert_eq!(so_surface_take(token) as usize, 0xBEEF);
    assert!(so_surface_take(token).is_null());
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}

unsafe extern "C" fn record_present(ctx: *mut c_void, texture: i64, surface: *mut c_void) {
    // SAFETY: the test passes a leaked `mpsc::Sender` as `ctx`.
    let tx = unsafe { &*(ctx as *const mpsc::Sender<(i64, usize, usize)>) };
    assert!(!surface.is_null());
    // SAFETY: the core passes a live IOSurface for the duration of the call.
    let size = unsafe { (IOSurfaceGetWidth(surface), IOSurfaceGetHeight(surface)) };
    let _ = tx.send((texture, size.0, size.1));
}

fn grey_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&vec![200u8; (width * height * 3) as usize])
        .unwrap();
    drop(writer);
    bytes
}

/// The `ok` value of the response to `request_id`.
fn response(rx: &mpsc::Receiver<Vec<u8>>, request_id: u64) -> serde_json::Value {
    let prefix = format!(r#"{{"k":"res","id":{request_id},"#);
    let text = next_matching(rx, |t| t.starts_with(&prefix));
    let envelope: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(envelope.get("err").is_none(), "{text}");
    envelope["ok"].clone()
}

#[test]
fn the_surface_presenter_gets_every_frame_of_an_attached_session() {
    init();
    // Registering nothing is fine, before or after the core exists.
    // SAFETY: a null callback removes the registration; nothing is called.
    assert_eq!(
        unsafe { so_set_surface_presenter(None, std::ptr::null_mut()) },
        status::OK
    );
    let (tx, presents) = mpsc::channel::<(i64, usize, usize)>();
    let ctx = Box::into_raw(Box::new(tx)) as *mut c_void;
    // SAFETY: a valid callback and a leaked context that outlives the test.
    assert_eq!(
        unsafe { so_set_surface_presenter(Some(record_present), ctx) },
        status::OK
    );

    // A capture to edit, put in without looking at the screen.
    let global = running().unwrap();
    let item = global
        .runtime
        .block_on(global.core.import_still(grey_png(320, 200), 2.0))
        .unwrap();

    let (sink, rx) = attach_collector();
    let payload = serde_json::json!({"id": item.id}).to_string();
    call(sink, 500, showoff_types::Op::EditOpen, &payload);
    let session = response(&rx, 500)["session"].as_u64().unwrap();

    let payload = serde_json::json!({"session": session, "texture": 77}).to_string();
    call(sink, 501, showoff_types::Op::EditAttachTexture, &payload);
    let text = next_matching(&rx, |t| t.starts_with(r#"{"k":"res","id":501,"#));
    if text.contains(r#""code":"engine""#) {
        eprintln!("skipped: no preview on this machine ({text})");
        return;
    }
    assert_eq!(text, r#"{"k":"res","id":501,"ok":{}}"#);
    // The newest frame shown so far. (A session left alone for a quarter of
    // a second presents once more, so there may be more than one.)
    let shown = || presents.try_iter().last();
    // The current frame was presented before the reply.
    assert_eq!(shown(), Some((77, 320, 200)));

    // A change presents again; a crop presents a surface of the new size.
    let apply = |id: u64, command: serde_json::Value| {
        let payload = serde_json::json!({"session": session, "command": command}).to_string();
        call(sink, id, showoff_types::Op::EditApply, &payload);
        response(&rx, id)
    };
    apply(
        502,
        serde_json::json!({"kind": "add", "shape": {
            "kind": "ellipse", "rect": {"x": 10, "y": 10, "w": 100, "h": 60}}}),
    );
    assert_eq!(shown(), Some((77, 320, 200)));
    apply(
        503,
        serde_json::json!({"kind": "set_crop", "crop": {"x": 0, "y": 0, "w": 160, "h": 90}}),
    );
    assert_eq!(shown(), Some((77, 160, 90)));

    // With the presenter removed, changes are no longer shown.
    // SAFETY: as above.
    assert_eq!(
        unsafe { so_set_surface_presenter(None, std::ptr::null_mut()) },
        status::OK
    );
    let _ = shown();
    apply(504, serde_json::json!({"kind": "set_crop", "crop": null}));
    assert_eq!(shown(), None);

    let payload = serde_json::json!({"session": session}).to_string();
    call(sink, 505, showoff_types::Op::EditClose, &payload);
    let closed = response(&rx, 505);
    assert_eq!(closed["edited"], serde_json::json!(true));
    assert_eq!(so_detach(sink), status::OK);
}
