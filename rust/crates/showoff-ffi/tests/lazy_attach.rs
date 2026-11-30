//! The core created by the first attach, with nobody calling `so_core_init`
//! first: what `dart test` does. Its own test binary, because there is one
//! core per process.

use std::ffi::c_void;
use std::sync::mpsc;
use std::time::Duration;

use showoff_ffi::{so_attach_callback, so_call, so_core_init, so_detach, status};

unsafe extern "C" fn collect(ctx: *mut c_void, bytes: *const u8, len: usize) {
    // SAFETY: the test passes a leaked `mpsc::Sender` as `ctx`.
    let tx = unsafe { &*(ctx as *const mpsc::Sender<Vec<u8>>) };
    // SAFETY: the core guarantees `len` readable bytes for the call.
    let _ = tx.send(unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec());
}

#[test]
fn the_first_attach_creates_the_core_and_honours_the_environment() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: this is the only test in this binary and no other thread has
    // been started yet, so nothing reads the environment concurrently.
    unsafe { std::env::set_var("SHOWOFF_DATA_DIR", dir.path()) };

    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let ctx = Box::into_raw(Box::new(tx)) as *mut c_void;
    let mut sink = 0u32;
    // SAFETY: valid callback, leaked context, writable out pointer.
    assert_eq!(
        unsafe { so_attach_callback(Some(collect), ctx, &mut sink) },
        status::OK
    );

    // core.info
    // SAFETY: null payload with zero length is allowed.
    assert_eq!(
        unsafe { so_call(sink, 1, 2, std::ptr::null(), 0) },
        status::OK
    );
    let bytes = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let envelope: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        envelope["ok"]["data_dir"]
            .as_str()
            .map(std::path::Path::new),
        Some(dir.path())
    );

    // settings.set writes under the data root and nowhere else.
    let patch = br#"{"show_thumbnail":false}"#;
    // SAFETY: a readable buffer of the given length.
    assert_eq!(
        unsafe { so_call(sink, 2, 21, patch.as_ptr(), patch.len()) },
        status::OK
    );
    let mut saw_response = false;
    let mut saw_event = false;
    while !(saw_response && saw_event) {
        let bytes = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let envelope: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        if envelope["k"] == "res" {
            assert_eq!(envelope["id"], 2);
            assert_eq!(envelope["ok"]["show_thumbnail"], false);
            saw_response = true;
        } else {
            assert_eq!(envelope["t"], "settings.changed");
            assert_eq!(envelope["v"]["settings"]["show_thumbnail"], false);
            saw_event = true;
        }
    }
    assert!(dir.path().join("settings.json").is_file());

    // A late `so_core_init` without an opinion is fine.
    // SAFETY: null with zero length is allowed.
    assert_eq!(unsafe { so_core_init(std::ptr::null(), 0) }, status::OK);
    assert_eq!(so_detach(sink), status::OK);
}
